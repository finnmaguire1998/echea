//! The Sound tab: a card for the instrument and one for each effect, side by side in the
//! order that the sound travels.
//!
//! The controls come from each device's own description, so there is no list
//! of them here. Each kind of instrument gets a card of its own when it is first shown.

use std::{
    array,
    cell::Cell as Flag,
    collections::BTreeSet,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

use fq_devices::{
    cloud, compressor,
    controls::WAVE_1,
    crush, drive,
    drum_kit::{self, PLACES},
    echo, equaliser, filter, halo, kit_dials, limiter,
    presets::{self, Preset},
    reverb, sampler, smear, soften_s, tone, utility,
};
use fq_engine::{
    device::{DeviceDescriptor, ParameterDescriptor, ParameterId},
    meter::{Peak, Piece, Reading},
    scope::Scope,
};
use fq_model::{Command, ControlId, DeviceId, PresetId, Song, Sound, SoundFile, Track, TrackId};
use fq_model::{Effect, Pad as ModelPad, PadId, Recorded, Zone};
use fq_ui::{
    accesskit,
    button::Button,
    dial::{ARROW, Dial},
    graph::{Drawing, Graph},
    menu::{MenuButton, MenuItem},
    tree::{Action, LayoutCtx, Size, Tree, Widget, WidgetId},
};

use crate::reflow::Reflow;
use crate::{
    card::{Body, Card, Drums, FileName, Header, Name},
    chain::Chain,
    cloud_picture::CloudPicture,
    compressor_panel::Press,
    control::{Block, Cell, Control, dial_range, shown},
    dimming::Dimming,
    effect_row::{self, EFFECTS, EffectCard, ON_NOTES, Request},
    equaliser_panel::Followed,
    filter_panel::Sentence,
    knobs::Target,
    label::Label,
    level::Level,
    live_sound::{InSight, LiveSound, Moved, Part},
    loader::{Prepared, Trouble, recordings},
    pad::Pad,
    pad_card::{PadCard, Start},
    pads::{Asked, PadBoard, PadFace},
    piano_roll,
    pictures::{Picture, Shape},
    rack::{self, BANK},
    route_map::{self, Place, RouteMap, Stop},
    shell::Panel,
    sound::known_instrument,
    sound_history::HistoryPicture,
    synth_cards::{self, SynthCards},
    synth_panels::{self, State, Waves},
    tool::{Face, Tool},
    waveform::{self, Waveform},
};
use fq_format::SongId;

/// What the list calls a sound that this version does not have.
const UNKNOWN_SOUND: &str = "Unknown sound";
const PUT_BACK: &str = "Put back";
const ADD_WAVE: &str = "+ Add wave";
const FULL_OF_WAVES: &str = "A sound can have four waves";
const ADD: &str = "+ Effect";
const ADD_PANEL: &str = "+ Add panel";
/// The three groups of what it adds.
const CHANGE_THE_NOTES: &str = "Change the notes";
const SHAPE_EACH_NOTE: &str = "Shape each note";
const EFFECTS_TITLE: &str = "Effects";
const ALREADY_ADDED: &str = "Already added";
/// The effects in that list, in its order.
const PANEL_EFFECTS: [&str; 14] = [
    echo::ID,
    tone::ID,
    filter::ID,
    utility::ID,
    reverb::ID,
    crush::ID,
    drive::ID,
    compressor::ID,
    limiter::ID,
    equaliser::ID,
    soften_s::ID,
    cloud::ID,
    halo::ID,
    smear::ID,
];
const TURN: &str = "Turn into pads";

/// Controls of the sampler. These ids are permanent.
const FADE_OUT: ParameterId = ParameterId(4);
pub const OWN_PITCH: ControlId = ControlId(6);
/// Hit or Hold.
pub const PLAY: ControlId = ControlId(7);
const LOOP: ParameterId = ParameterId(8);
const BEND_RANGE: ParameterId = ParameterId(9);

/// Lets someone choose another file for a sampler.
const REPLACE: &str = "Replace";
/// Moves a loop that no longer fits the song's key.
const FIT: &str = "Fit the key";
const NO_LONGER_FITS: &str = "No longer fits the song";
const NO_SOUND: &str = "No sound";
/// On the card of an instrument whose recordings are being read.
const LOADING: &str = "Loading";

const UNKNOWN: &str = "This version of Echea cannot play this instrument. It is kept in your song.";

/// How fast cards scroll while one is held near a side, in points a second.
const DRIFT: f32 = 900.0;
/// After a longer wait, they carry on as if it had been this long.
const LONGEST_FRAME: Duration = Duration::from_millis(50);

/// Whose sound a card shows.
#[derive(Clone, Copy, PartialEq)]
enum Owner {
    Instrument(TrackId, Option<PadId>),
    Effect(DeviceId),
}

/// How somebody changed a sound in this panel.
#[derive(Clone, Copy)]
enum How {
    /// A dial or a point was turned or dragged.
    Turned,
    /// It was chosen, such as from a list or with Put back.
    Chosen,
}

/// How the sound that a card is about to show differs from its last one.
#[derive(Clone, Copy, Default)]
struct Difference {
    any: bool,
    /// Another sound or setting, several controls at once, or one that is chosen from a
    /// list, such as a wave's shape.
    big: bool,
}

impl Difference {
    /// Whether the dials and pictures should travel there. What a dial or a point was
    /// turned to is there at once.
    fn travels(self, how: Option<How>) -> bool {
        match how {
            Some(How::Turned) => false,
            Some(How::Chosen) => self.any,
            None => self.big,
        }
    }
}

/// How many choices are remembered, so that Undo and Redo of one travel.
const CHOICES_KEPT: usize = 200;

/// The sound that each card showed last.
#[derive(Default)]
struct OnCards {
    last: std::collections::HashMap<WidgetId, (Owner, Sound)>,
    /// What was chosen here, such as with Put back: the sound before and after.
    chosen: std::collections::VecDeque<(Sound, Sound)>,
}

impl OnCards {
    /// Notes what a card is about to show. Nothing differs from what another owner showed.
    fn show(
        &mut self,
        card: WidgetId,
        (owner, sound): (Owner, &Sound),
        controls: &[Control],
        how: Option<How>,
    ) -> Difference {
        let old = self.last.insert(card, (owner, sound.clone()));
        let Some((_, old)) = old.filter(|(other, _)| *other == owner) else {
            return Difference::default();
        };
        let changed = |control: &&Control| control.value(&old) != control.value(sound);
        let mut changes = controls.iter().filter(changed);
        let is_choice = |control: &Control| {
            matches!(
                control.parameter.kind,
                fq_engine::device::ParameterKind::Choice { .. }
            )
        };
        let first = changes.next();
        let another = old.preset() != sound.preset();
        let any = another || first.is_some();
        let big = another || first.is_some_and(is_choice) || changes.next().is_some();
        if any && matches!(how, Some(How::Chosen)) {
            self.chosen.push_back((old.clone(), sound.clone()));
            if self.chosen.len() > CHOICES_KEPT {
                self.chosen.pop_front();
            }
        }
        // Nobody here made this change, so it may be Undo or Redo of a choice.
        let again = any
            && how.is_none()
            && self.chosen.iter().any(|(before, after)| {
                (*before == old && after == sound) || (*after == old && before == sound)
            });
        Difference {
            any,
            big: big || again,
        }
    }
}

/// What a card is for, however the widgets are dealt.
#[derive(PartialEq)]
enum CardKey {
    Effect(DeviceId),
    Instrument,
    Other(WidgetId),
    Add,
}

/// The Sound tab's widgets. The song decides what they show.
pub struct SoundPanel {
    /// Holds the pads of a drum rack, and the cards.
    area: WidgetId,
    /// Holds every card.
    chain: WidgetId,
    /// The widgets around the pads of a drum rack.
    pub board: PadBoard,
    pad_card: PadCard,
    /// The track is a drum rack.
    is_rack: bool,
    /// The track holds sound, so it has effects and no instrument.
    is_sound: bool,
    /// "All drums": the cards are the effects of the track, not of a pad. This and the two
    /// below are not part of the song.
    all_drums: bool,
    /// The pad whose cards show.
    pad: Option<PadId>,
    /// The other pads that are chosen with it.
    also: BTreeSet<PadId>,
    /// Where their values were when a movement of a dial began.
    start: Start,
    /// The first note of the sixteen pads that show.
    bank: u8,
    /// What plays the chosen pad, as it was last shown.
    pad_device: Option<DeviceId>,
    /// The note of the chosen pad, as it was last shown.
    pad_note_of: Option<u8>,
    /// The pads that are soloed.
    pub solo: BTreeSet<PadId>,
    /// The effect of which only the change is heard.
    pub change_of: Option<DeviceId>,
    /// A pad has been copied, so that it can be pasted.
    pub pad_copied: bool,
    /// The track that is shown.
    track: TrackId,
    /// The effect that was chosen last, or `None` for the instrument. It is not part of the
    /// song, so it is neither saved nor undone.
    chosen: Option<DeviceId>,
    /// The chosen card has to come into view.
    reveal: bool,
    /// The card that is being dragged.
    lift: Option<Lift>,
    /// Whether an effect has been copied, so that "Paste effect" can be chosen.
    pub can_paste: bool,
    /// One for each kind of instrument that has been shown.
    instruments: Vec<Instrument>,
    /// Which of them is shown.
    shown: usize,
    /// Where the instrument's sound is in its list, if it has one that this version has.
    item: Option<usize>,
    /// Enough for every track that has been shown.
    effects: Vec<EffectCard>,
    /// What each card showed last, so that only a change of that travels.
    on_cards: OnCards,
    /// How somebody here made the change that is about to show, if they did.
    how: std::cell::Cell<Option<How>>,
    reflow: Reflow<CardKey, (SongId, TrackId, Option<PadId>, bool)>,
    /// Which of them each effect of the track has, in order.
    row: Vec<usize>,
    /// Where the effect is that changes the notes, whose card is before the instrument.
    notes: Option<usize>,
    add: WidgetId,
    /// Takes the place of `add` when there is no room for more.
    full: WidgetId,
    /// "+ Add panel" of a synth, on the map, and after the last card of a low panel.
    add_panel: [WidgetId; 2],
    /// The way that a synth's sound takes.
    map: WidgetId,
    /// The panels that the synth shows, in order. Empty for other instruments.
    panels: Vec<synth_panels::Panel>,
    /// The panel of the synth that was gone to last, as `chosen` is for the effects.
    at_panel: Option<synth_panels::Panel>,
    /// Which waves the synth has.
    waves: Waves,
    /// The wave that was added or brought into view last, which is where the keyboard starts.
    at_wave: Option<usize>,
}

/// What reading a sampler's sound has shown so far.
#[derive(Clone, Default)]
pub struct Heard {
    /// Whether it has two sides. `None` until it is ready.
    pub stereo: Option<bool>,
    /// Why it cannot be played.
    pub trouble: Option<Trouble>,
    /// It is a loop that no longer fits the song\'s key.
    pub misfit: bool,
    /// The sound itself, once it is ready, unless it is one of many recordings.
    pub sound: Option<Prepared>,
}

#[derive(Clone, Copy)]
struct Lift {
    /// Counted from the instrument.
    card: usize,
    /// Where the pointer is, from the left of the panel.
    x: f32,
    /// When the cards last scrolled.
    last: Instant,
}

/// A frequency with the note closest to it, such as "A2, 110 Hz".
fn named_hertz(hertz: f32) -> String {
    let pitch = 69.0 + 12.0 * (hertz / 440.0).log2();
    let note = piano_roll::name(pitch.round() as u8);
    format!("{note}, {}", shown(hertz.into(), "Hz", false))
}

/// The controls and pictures of one device.
#[derive(Default)]
pub struct Shown {
    pub controls: Vec<Control>,
    pictures: Vec<(WidgetId, Picture)>,
    /// What the keyboard moves: a widget, its picture and which point it is.
    keys: Vec<(WidgetId, WidgetId, usize)>,
    /// Each drum's sound, and the values that it was made from.
    hits: Vec<(Vec<f32>, Shape)>,
}

impl Shown {
    pub fn add_picture(&mut self, tree: &mut Tree, parent: WidgetId, picture: Picture) -> WidgetId {
        let id = tree.add(parent, picture.graph());
        self.pictures.push((id, picture));
        let keys = Graph::add_keys(tree, id, picture.most_points());
        let keys = keys.into_iter().enumerate();
        self.keys.extend(keys.map(|(point, key)| (key, id, point)));
        id
    }

    /// What this widget shows, if it is one of the pictures or belongs to one.
    pub fn picture(&self, id: WidgetId) -> Option<Picture> {
        let mut pictures = self.pictures.iter();
        pictures.find(|(other, _)| *other == id).map(|(_, p)| *p)
    }

    /// What the keyboard moves in this picture.
    pub fn keys_of(&self, picture: WidgetId) -> Vec<WidgetId> {
        let keys = self.keys.iter().filter(|(_, of, _)| *of == picture);
        keys.map(|(key, ..)| *key).collect()
    }

    pub fn parameter(&self, id: ParameterId) -> Option<&ParameterDescriptor> {
        self.find(id).map(|control| &control.parameter)
    }

    /// The edit that gives a control this value.
    pub fn set(&self, id: ParameterId, value: f32, device: DeviceId) -> Option<Command> {
        Some(self.find(id)?.set(value, device))
    }

    /// The edit that turns the control of a point one step, as its dial would.
    fn step(
        &self,
        key: WidgetId,
        way: [i8; 2],
        sound: &Sound,
        device: DeviceId,
    ) -> Option<Command> {
        let (_, graph, point) = self.keys.iter().find(|(other, ..)| *other == key)?;
        let (_, picture) = self.pictures.iter().find(|(id, _)| id == graph)?;
        let [across, up] = picture.arrows(*point);
        let (id, steps) = if way[0] != 0 {
            (across, way[0])
        } else {
            (up, way[1])
        };
        let control = self.find(id)?;
        let range = dial_range(&control.parameter)?;
        let value = control.value(sound).into();
        let value = range.stepped(value, f64::from(steps) * ARROW);
        Some(control.set(value as f32, device))
    }

    fn find(&self, id: ParameterId) -> Option<&Control> {
        self.controls
            .iter()
            .find(|control| control.parameter.id == id)
    }

    pub fn value(&self, sound: &Sound, id: ParameterId) -> f32 {
        self.find(id).map_or(0.0, |control| control.value(sound))
    }

    /// The shape of the drum in a picture.
    fn hit(&self, picture: Picture) -> Option<&Shape> {
        match picture {
            Picture::Drum(place) => self.hits.get(place).map(|(_, shape)| shape),
            _ => None,
        }
    }

    /// Makes the shapes of the drums that sound different now.
    fn hear_drums(&mut self, sound: &Sound) {
        for place in 0..self.hits.len() {
            // Everything but its level changes the shape.
            let own = self.controls.iter().filter(|control| {
                let ParameterId(id) = control.parameter.id;
                !control.parameter.main && id / 10 == place as u32 + 1
            });
            let values: Vec<_> = own.map(|control| control.value(sound)).collect();
            if self.hits[place].0 != values || self.hits[place].1.levels.is_empty() {
                let shape = Shape::new(place, &|id| self.value(sound, id));
                self.hits[place] = (values, shape);
            }
        }
    }

    /// Makes every control and picture agree with the device. `color` is the place of the
    /// track's colour. Returns whether anything changed.
    pub fn show(&mut self, tree: &mut Tree, sound: &Sound, color: u8, travel: bool) -> bool {
        let mut changed = false;
        for control in &self.controls {
            changed |= control.show(tree, sound, travel).1;
        }
        self.hear_drums(sound);
        for (id, picture) in &self.pictures {
            let (drawing, points) = picture.draw(
                &|id| self.value(sound, id),
                &|id| Some(&self.find(id)?.parameter),
                self.hit(*picture),
            );
            let graph = tree.get_mut::<Graph>(*id);
            let graph = graph.expect("this widget is a picture");
            changed |= if travel {
                graph.travel_to(color, drawing, points, picture.travel_time())
            } else {
                graph.show(color, drawing, points)
            };
        }
        changed
    }

    /// The edits that an action asks for. Empty if the widget is not one of these. `usual` is
    /// what a control goes back to.
    pub fn respond(
        &self,
        id: WidgetId,
        action: &Action,
        sound: &Sound,
        device: DeviceId,
        usual: impl Fn(&Control) -> f32,
    ) -> Vec<Command> {
        let mut controls = self.controls.iter().filter(|control| control.id == id);
        if let Some(edit) = controls.find_map(|control| control.edit(action, device)) {
            return vec![edit];
        }
        if let Action::PointStepped(_, way) = *action {
            return self.step(id, way, sound, device).into_iter().collect();
        }
        let mut pictures = self.pictures.iter();
        let Some((_, picture)) = pictures.find(|(other, _)| *other == id) else {
            return Vec::new();
        };
        let values = match *action {
            Action::PointMoved(point, to) => picture.moved(
                point,
                to,
                &|id| self.value(sound, id),
                &|id| Some(&self.find(id)?.parameter),
                self.hit(*picture),
            ),
            Action::PointReset(point) => {
                let ids = picture.resets(point).into_iter();
                let usual = ids.filter_map(|id| Some((id, usual(self.find(id)?))));
                usual.collect()
            }
            _ => Vec::new(),
        };
        let edits = values.into_iter().filter_map(|(id, value)| {
            let control = self.find(id)?;
            Some(control.set(value, device))
        });
        edits.collect()
    }
}

/// The card of one kind of instrument.
struct Instrument {
    /// The same as [`Track::kind`], or `None` for all those that this version does not have.
    kind: Option<String>,
    /// It is the sampler of a pad, which has fewer controls.
    on_pad: bool,
    card: WidgetId,
    name: WidgetId,
    meter: WidgetId,
    /// What only the synth has.
    synth: Option<Box<SynthCards>>,
    /// What is about its sounds, if it has a list of them.
    sounds: Option<SoundTools>,
    /// The pads of a drum kit, in the order of [`PLACES`].
    pads: Vec<WidgetId>,
    /// Plays the chosen drum.
    hear: Option<WidgetId>,
    /// "Turn into pads", on the card of a drum kit.
    turn: Option<WidgetId>,
    /// What is about its sound file, if it is a sampler.
    file: Option<FileTools>,
    /// What an instrument made of many recordings is called, and whether they are ready.
    recorded: Option<[WidgetId; 2]>,
    /// Which drum's controls show.
    drum: usize,
    shown: Shown,
    /// The sounds that come with this kind of instrument.
    presets: &'static [Preset],
    /// The place in `presets` of each item in the list. Empty if there are no presets.
    order: Vec<usize>,
}

struct FileTools {
    name: WidgetId,
    /// Its length, and whether it is in stereo.
    about: WidgetId,
    replace: WidgetId,
    /// Shows beside it while the loop does not fit the song's key.
    fit: WidgetId,
    /// The picture of the sound, and its edges for the keyboard.
    wave: WidgetId,
    edges: [WidgetId; 4],
    /// Why there is nothing to turn.
    message: WidgetId,
    /// The controls, while the message is in their place.
    hidden: Option<Body>,
}

struct SoundTools {
    list: WidgetId,
    before: WidgetId,
    after: WidgetId,
    /// Only the synth has it.
    add_wave: Option<WidgetId>,
    put_back: WidgetId,
}

/// Which sound someone asked for.
enum Pick {
    /// The one at this place in the list.
    Item(usize),
    Before,
    After,
    /// The one that the track has, as it came.
    Same,
}

fn meter_of(tree: &mut Tree, id: WidgetId) -> &mut Level {
    let meter = tree.get_mut::<Level>(id);
    meter.expect("this widget is a meter")
}

fn wave_of(tree: &mut Tree, id: WidgetId) -> &mut Waveform {
    let wave = tree.get_mut::<Waveform>(id);
    wave.expect("this widget is the picture of a sound")
}

const PASTE: &str = "Paste effect";

/// The last item of both lists of what can be added.
fn paste_item(usable: bool) -> MenuItem {
    let item = MenuItem::new(PASTE).line_above();
    if usable { item } else { item.disabled() }
}

/// What "+ Effect" has: every effect, then "Paste effect".
pub fn add_items(can_paste: bool) -> Vec<MenuItem> {
    let effects = EFFECTS.map(|(name, _)| MenuItem::new(name));
    effects.into_iter().chain([paste_item(can_paste)]).collect()
}

/// What an item of "+ Effect" asks for.
pub fn added_from_menu(item: usize) -> Request {
    EFFECTS
        .get(item)
        .map_or(Request::Paste, |(_, kind)| Request::Add(kind))
}

fn card(tree: &mut Tree, id: WidgetId) -> &mut Card {
    let card = tree.get_mut::<Card>(id);
    card.expect("this widget is a card")
}

impl SoundPanel {
    /// Adds the widgets below `parent`, and shows this track of the song.
    pub fn new(tree: &mut Tree, parent: WidgetId, song: &Song, track: TrackId) -> Self {
        let map_shows = Rc::new(Flag::new(false));
        let area = tree.add(
            parent,
            SoundArea {
                parts: [parent; 3],
                pads: false,
                has_map: false,
                map_shows: Rc::clone(&map_shows),
            },
        );
        let items = add_items(false);
        let (board_holder, board) = PadBoard::new(tree, area, items.clone());
        let add_panel = || MenuButton::new(ADD_PANEL, Vec::new());
        let (map, map_add) = RouteMap::add(tree, area, |tree, map| tree.add(map, add_panel()));
        let chain = tree.add(area, Chain::new(map_shows));
        let area_widget = tree.get_mut::<SoundArea>(area);
        area_widget.expect("this widget is the area").parts = [board_holder, map, chain];
        let pad_card = PadCard::new(tree, chain);
        let mut panel = Self {
            on_cards: OnCards::default(),
            how: std::cell::Cell::new(None),
            reflow: Reflow::default(),
            area,
            chain,
            board,
            pad_card,
            is_rack: false,
            is_sound: false,
            all_drums: false,
            pad: None,
            also: BTreeSet::new(),
            start: Start::default(),
            bank: rack::BANKS[3],
            pad_device: None,
            pad_note_of: None,
            solo: BTreeSet::new(),
            change_of: None,
            pad_copied: false,
            track,
            chosen: None,
            reveal: false,
            lift: None,
            can_paste: false,
            instruments: Vec::new(),
            shown: 0,
            item: None,
            effects: Vec::new(),
            row: Vec::new(),
            notes: None,
            add: tree.add(chain, MenuButton::new(ADD, items)),
            full: tree.add(chain, Button::new(ADD).disabled()),
            add_panel: [map_add, tree.add(chain, add_panel())],
            map,
            panels: Vec::new(),
            at_panel: None,
            waves: [true, true, false, false],
            at_wave: None,
        };
        panel.show(tree, song, track, |_| Heard::default());
        panel
    }

    fn now(&self) -> &Instrument {
        &self.instruments[self.shown]
    }

    /// The card of the chosen effect.
    fn chosen_card(&self) -> Option<&EffectCard> {
        let chosen = self.chosen?;
        let mut cards = self.row.iter().map(|place| &self.effects[*place]);
        cards.find(|card| card.effect == Some(chosen))
    }

    /// The place of the chosen pad among those that show.
    fn pad_note_place(&self) -> Option<usize> {
        let note = self.pad_note_of?;
        let place = note.checked_sub(self.bank)?;
        (place < BANK).then_some(usize::from(place))
    }

    /// The keyboard goes to the list of presets, or to the first control.
    pub fn panel(&self) -> Panel {
        let now = self.now();
        let first = |controls: &[Control]| controls.first().map(|control| control.id);
        let focus = match (self.chosen_card(), &now.sounds, &now.file) {
            (Some(card), ..) => card.first(),
            (None, Some(sounds), _) => Some(sounds.list),
            // Its controls are hidden while it has nothing to play.
            (None, None, Some(file)) if file.hidden.is_some() => Some(file.replace),
            (None, None, Some(_)) => first(&now.shown.controls),
            (None, None, None) => now.pads.get(now.drum).copied(),
        };
        let of_panel = || {
            let panel = self.at_panel.filter(|panel| self.has_panel(*panel))?;
            now.synth.as_ref()?.first(panel, &now.shown)
        };
        let of_wave = || {
            let wave = self.at_wave.filter(|wave| self.waves[*wave])?;
            Some(now.synth.as_ref()?.core.waves[wave].list)
        };
        let focus = of_wave().or_else(of_panel).or(focus);
        // On a rack, the keyboard starts at the pad.
        let pad_widget = self.is_rack.then(|| {
            self.pad_note_place()
                .map_or(self.board.all, |i| self.board.pads[i])
        });
        let focus = pad_widget.or(focus);
        Panel {
            id: self.area,
            focus: focus.unwrap_or(self.chain),
            tools: Vec::new(),
        }
    }

    /// The button that chooses another file, if the instrument is a sampler.
    pub fn replace(&self) -> Option<WidgetId> {
        self.now().file.as_ref().map(|file| file.replace)
    }

    /// Makes every card agree with this track of the song. Returns whether anything
    /// changed. If another kind of device is chosen, so did [`panel`](Self::panel).
    ///
    /// The chosen effect stays chosen while the track has it. Otherwise the instrument is.
    /// `heard` says what is known about a sound file, by its name in `media/`.
    pub fn show(
        &mut self,
        tree: &mut Tree,
        song: &Song,
        track: TrackId,
        heard: impl Fn(&str) -> Heard,
    ) -> bool {
        let shown = song.track(track).expect("the chosen track is in the song");
        let is_other = std::mem::replace(&mut self.track, track) != track;
        if is_other {
            self.choose(None);
            (self.pad, self.all_drums, self.bank) = (None, false, rack::BANKS[3]);
            self.also.clear();
            for meter in self.meters() {
                meter_of(tree, meter).clear();
            }
            for card in &mut self.effects {
                card.forget_picture(tree);
            }
        }
        let old_place = self.chosen_place();
        let mut changed = self.follow_pads(shown);
        let pad = self.pad.and_then(|id| pad_of(shown, id));
        self.pad_note_of = pad.map(|pad| pad.info().note);
        self.pad_device = pad.map(|pad| pad.instrument().0);
        let row = if self.is_several() {
            Vec::new()
        } else {
            row_of(shown, pad)
        };
        self.chosen = self
            .chosen
            .filter(|id| effect_row::place_of(&row, *id).is_some());
        let color = shown.info().color;
        self.shown = match pad {
            Some(pad) => self.place_for(tree, pad.kind(), true),
            None if self.is_rack || self.is_sound => self.shown,
            None => self.place_for(tree, shown.kind(), false),
        };
        let sound = pad.map_or(shown.instrument().1, |pad| pad.instrument().1);
        let color = pad.map_or(color, |pad| pad.info().color);
        let how = self.how.get();
        let mut differs = false;
        let (item, shown_changed) = if self.has_instrument() {
            let instrument = &mut self.instruments[self.shown];
            let was = self.on_cards.show(
                instrument.card,
                (Owner::Instrument(track, self.pad), sound),
                &instrument.shown.controls,
                how,
            );
            differs |= was.any;
            instrument.show(tree, sound, color, was.travels(how))
        } else {
            (None, false)
        };
        changed |= shown_changed;
        self.item = item;
        self.panels = synth_panels::Panel::ALL.into();
        let is_synth = self.is_synth();
        self.panels
            .retain(|panel| is_synth && synth_panels::state(*panel, sound) != State::Hidden);
        self.waves = synth_panels::waves_there(sound);
        changed |= self.show_kit(tree, shown, pad.filter(|_| !self.is_several()));
        if self.is_several() {
            let pads = self.pads_of(shown);
            let solo = pads.iter().all(|(id, _)| self.solo.contains(id));
            changed |= self.pad_card.show_several(tree, &pads, solo);
        } else if let (Some(id), Some(pad)) = (self.pad, pad) {
            let solo = self.solo.contains(&id);
            changed |= self.pad_card.show(tree, shown, (id, pad), solo);
        }
        let zone = pad.map_or(shown.zone(), |pad| pad.zone());
        if let Some(recorded) = shown.recorded().filter(|_| pad.is_none()) {
            changed |= self.instruments[self.shown].show_recorded(tree, recorded, &heard);
        }
        let heard = zone.map_or(Heard::default(), |zone| heard(&zone.sound.file));
        let device = pad.map_or(shown.instrument().0, |pad| pad.instrument().0);
        let part = zone.map(|zone| (device, zone));
        changed |= self.instruments[self.shown].show_file(tree, part, (sound, color), heard);
        // The others let go of their sounds, and forget how far they were zoomed in.
        for (place, other) in self.instruments.iter().enumerate() {
            if let Some(file) = other.file.as_ref().filter(|_| place != self.shown) {
                wave_of(tree, file.wave).show(None, None, false, color);
            }
        }

        self.row = EffectCard::deal(&mut self.effects, tree, self.chain, &row);
        // A rack gives each pad an instrument, and has nothing before them.
        self.notes = effect_row::on_notes(&row).filter(|_| !self.is_rack);
        let names = effect_row::names(&row, self.is_synth());
        let effects = row.iter().zip(&names);
        let full = song.echoes_and_reverbs() >= Song::MOST_ECHOES_AND_REVERBS;
        let has_room = row.len() < Track::MOST_EFFECTS;
        for (place, ((id, effect), name)) in effects.enumerate() {
            let card = &mut self.effects[self.row[place]];
            let lit = self.chosen == Some(*id);
            let at = effect_row::standing(&row, place);
            let is_notes = self.notes == Some(place);
            let can_copy = has_room && !is_notes && !(full && effect.is_echo_or_reverb());
            let now = effect_row::Now {
                on: effect.is_on(),
                plays: effect_row::plays(song, *id),
                hears_change: self.change_of == Some(*id),
                room: can_copy,
                on_pad: self.pad.is_some(),
            };
            let travel = self.on_cards.show(
                card.card,
                (Owner::Effect(*id), effect.sound()),
                card.controls(),
                how,
            );
            let lit_and_travel = (color, lit, travel.travels(how));
            differs |= travel.any;
            changed |= card.show(tree, effect, name, at, lit_and_travel, now);
        }
        // The change may come a look or two after the press that asked for it.
        if differs {
            self.how.set(None);
        }
        self.put_in_order(tree);
        let cards = self.cards_shown();
        let add = match has_room {
            // Effects are added to one pad at a time.
            _ if self.is_several() => None,
            _ if self.is_synth() => Some(self.add_panel[1]),
            true => Some(self.add),
            false => Some(self.full),
        };
        let items = add_items(self.can_paste);
        // The one above the pads of a drum track has the same items.
        for id in [self.add, self.board.add] {
            let menu = tree.get_mut::<MenuButton>(id);
            let menu = menu.expect("this widget is a menu");
            if menu.items() != items {
                menu.set_items(items.clone());
                changed = true;
            }
        }
        if self.is_synth() {
            changed |= self.show_map(tree, sound, color, &names, &row);
            changed |= self.show_add_panel(tree, has_room, full);
        }
        changed |= self.show_area(tree);
        let place = self.chosen_place();
        let lead = self.lead();
        // On a rack, the first card always stays.
        let fixed = if self.is_synth() || self.notes.is_some() {
            lead
        } else {
            1
        };
        let chain = self.chain(tree);
        changed |= chain.show(cards, add, fixed);
        if is_other {
            chain.rewind();
        }
        let follows = place.is_some() && place != old_place;
        if std::mem::take(&mut self.reveal) || follows {
            let panel = self
                .at_panel
                .and_then(|panel| self.panels.iter().position(|p| *p == panel));
            let first = usize::from(self.notes.is_some()) + panel.map_or(0, |panel| panel + 1);
            let card = place.map_or(first, |place| self.card_place(place));
            let waves = self.waves;
            let wave = self.at_wave.filter(|wave| is_synth && waves[*wave]);
            let chain = self.chain(tree);
            match wave {
                Some(wave) => chain.reveal_part(
                    card,
                    Box::new(move |height| synth_cards::place_of(wave, waves, height)),
                ),
                None => chain.reveal(card),
            }
            changed = true;
        }
        let no_room = song.tracks().count() >= Song::MOST_TRACKS;
        changed |= self.show_board(tree, shown, no_room);
        changed
    }

    /// Makes the dials of the whole kit agree with the track, and marks on the chosen pad's
    /// dials where they take it. Returns whether anything changed.
    fn show_kit(&self, tree: &mut Tree, track: &Track, pad: Option<&ModelPad>) -> bool {
        let dials = track.kit();
        let mut changed = false;
        for (id, value) in self
            .board
            .kit
            .into_iter()
            .zip([dials.pitch, dials.length, dials.punch])
        {
            let dial = tree.get_mut::<Dial>(id).expect("this widget is a dial");
            changed |= dial.set_value(value.into());
        }
        let sound = pad.map(|pad| pad.instrument().1);
        let moved = pad.map_or_else(Vec::new, |pad| {
            let sound = pad.instrument().1;
            let own = |id| sound.control(ControlId(id));
            let moved = (dials.pitch, dials.length, dials.punch);
            kit_dials::turned(pad.kind(), own, moved).collect()
        });
        // Every dial is gone through, so that a line does not stay behind on another track.
        for control in &self.instruments[self.shown].shown.controls {
            let turned = moved.iter().find(|(id, _)| *id == control.parameter.id.0);
            let turned = turned
                .map(|(_, value)| *value)
                .filter(|value| sound.is_some_and(|sound| *value != control.value(sound)));
            if let Some(dial) = tree.get_mut::<Dial>(control.id) {
                changed |= dial.set_shadow(turned.map(f64::from));
            }
        }
        changed
    }

    /// The dials and lists of the instrument that shows.
    #[cfg(test)]
    pub fn shown_controls(&self) -> &[Control] {
        &self.instruments[self.shown].shown.controls
    }

    /// Keeps the choice of pad to what the track has.
    fn follow_pads(&mut self, track: &Track) -> bool {
        let several = self.also.len();
        let was = (
            self.is_rack,
            self.is_sound,
            self.pad,
            self.all_drums,
            self.bank,
        );
        self.also.retain(|id| pad_of(track, *id).is_some());
        if self.pad.is_some_and(|id| pad_of(track, id).is_none()) {
            self.pad = self.also.pop_first();
        }
        self.is_rack = track.kind() == Track::RACK;
        self.is_sound = track.is_sound();
        if !self.is_rack {
            (self.pad, self.all_drums) = (None, false);
        } else if self.all_drums {
            self.pad = None;
        } else if self.pad.is_none_or(|id| pad_of(track, id).is_none()) {
            let found = track
                .pads()
                .find(|(_, pad)| rack::bank_of(pad.info().note) == self.bank)
                .or_else(|| track.pads().next());
            self.pad = found.map(|(id, _)| id);
            if let Some((_, pad)) = found {
                self.bank = rack::bank_of(pad.info().note);
            }
        }
        if !self.is_rack {
            self.also.clear();
        }
        several != self.also.len()
            || was
                != (
                    self.is_rack,
                    self.is_sound,
                    self.pad,
                    self.all_drums,
                    self.bank,
                )
    }

    /// Every button that adds to the track, whichever of them shows.
    pub fn add_buttons(&self) -> [WidgetId; 4] {
        let [map, after] = self.add_panel;
        [after, map, self.add, self.board.add]
    }

    /// Whether the instrument is the synth, which has panels.
    pub fn is_synth(&self) -> bool {
        self.has_instrument() && self.now().synth.is_some()
    }

    /// Makes the map agree with the sound and the effects. Returns whether anything changed.
    fn show_map(
        &self,
        tree: &mut Tree,
        sound: &Sound,
        color: u8,
        names: &[String],
        row: &effect_row::Row,
    ) -> bool {
        let panels = self.panels.iter().map(|panel| {
            let on = synth_panels::state(*panel, sound) == State::On;
            Stop {
                name: panel.name().to_owned(),
                on,
                waves: synth_panels::chosen_waves(*panel, sound),
            }
        });
        let notes = self.notes.and_then(|place| Some(row.get(place)?.1.is_on()));
        let effects = names.iter().zip(row).enumerate();
        let effects = effects.filter(|(place, _)| self.notes != Some(*place));
        let effects = effects.map(|(_, (name, (_, effect)))| Stop {
            name: name.clone(),
            on: effect.is_on(),
            waves: None,
        });
        let stops: Vec<_> = panels.chain(effects).collect();
        let waves = array::from_fn(|wave| synth_panels::wave_state(wave, sound));
        RouteMap::show(tree, self.map, (color, notes), waves, &stops)
    }

    /// Makes both lists of what can be added agree with what is there. Returns whether anything
    /// changed.
    fn show_add_panel(&self, tree: &mut Tree, has_room: bool, full: bool) -> bool {
        let title = |words: &str| MenuItem::new(words).disabled();
        let panels = synth_panels::Panel::ALL.map(|panel| {
            let item = MenuItem::new(panel.name());
            if self.panels.contains(&panel) {
                item.disabled().shortcut(ALREADY_ADDED)
            } else {
                item
            }
        });
        let effects = PANEL_EFFECTS.map(|kind| {
            let item = MenuItem::new(name_after_synth(kind));
            let is_refused = full && Effect::kind_is_echo_or_reverb(kind);
            if has_room && !is_refused {
                item
            } else {
                item.disabled()
            }
        });
        let notes = MenuItem::new(ON_NOTES.0);
        let notes = match self.notes {
            Some(_) => notes.disabled().shortcut(ALREADY_ADDED),
            None if has_room => notes,
            None => notes.disabled(),
        };
        let items: Vec<_> = [title(CHANGE_THE_NOTES), notes]
            .into_iter()
            .chain([title(SHAPE_EACH_NOTE).line_above()])
            .chain(panels)
            .chain([title(EFFECTS_TITLE).line_above()])
            .chain(effects)
            .chain([paste_item(self.can_paste && has_room)])
            .collect();
        let mut changed = false;
        for id in self.add_panel {
            let menu = tree.get_mut::<MenuButton>(id);
            let menu = menu.expect("this widget is a menu");
            if menu.items() != items {
                menu.set_items(items.clone());
                changed = true;
            }
        }
        changed
    }

    /// Says whether there are pads or a map beside the cards. Returns whether that is a change.
    fn show_area(&self, tree: &mut Tree) -> bool {
        let has_map = self.is_synth();
        let area = tree.get_mut::<SoundArea>(self.area);
        let area = area.expect("this widget is the area");
        std::mem::replace(&mut area.has_map, has_map) != has_map
    }

    /// What this item of "+ Add panel" adds.
    fn added_by(item: usize) -> Option<Request> {
        let panels = synth_panels::Panel::ALL;
        // The titles are items too.
        if item == 1 {
            return Some(Request::Add(ON_NOTES.1));
        }
        let place = item.checked_sub(3)?;
        if let Some(panel) = panels.get(place) {
            return Some(Request::AddPanel(*panel));
        }
        let place = place.checked_sub(panels.len() + 1)?;
        match PANEL_EFFECTS.get(place) {
            Some(kind) => Some(Request::Add(kind)),
            None => (place == PANEL_EFFECTS.len()).then_some(Request::Paste),
        }
    }

    /// What a press on a name of the map asks for.
    fn asked_of_map(&self, place: Place) -> Request {
        let stop = match place {
            Place::Waves => return Request::ShowInstrument,
            Place::Wave(wave) => return Request::ShowWave(wave),
            Place::Stop(stop) => stop,
        };
        match self.panels.get(stop) {
            Some(panel) => Request::ShowPanel(*panel),
            None => Request::Show(self.row_place(stop - self.panels.len())),
        }
    }

    /// The edits that a request about a panel or a wave leads to. Empty if nothing changes.
    pub fn panel_edits(&self, asked: Request, (song, track): (&Song, TrackId)) -> Vec<Command> {
        let shown = song.track(track).expect("the chosen track is in the song");
        let pad = self.pad.and_then(|id| pad_of(shown, id));
        let (device, sound) = pad.map_or_else(|| shown.instrument(), |pad| pad.instrument());
        let mut after = sound.clone();
        match asked {
            _ if !self.is_synth() => {}
            Request::AddPanel(panel) => synth_panels::add(&mut after, panel),
            Request::SwitchPanel(panel) => synth_panels::switch(&mut after, panel),
            Request::RemovePanel(panel) => synth_panels::remove(&mut after, panel),
            Request::AddWave => synth_panels::add_wave(&mut after),
            Request::SwitchWave(wave) => synth_panels::switch_wave(&mut after, wave),
            Request::RemoveWave(wave) => synth_panels::remove_wave(&mut after, wave),
            _ => {}
        }
        synth_panels::commands(sound, &after, device)
    }

    /// Whether the synth shows this panel.
    pub fn has_panel(&self, panel: synth_panels::Panel) -> bool {
        self.panels.contains(&panel)
    }

    /// Brings a panel of the synth into view. Show the song afterwards.
    pub fn go_to_panel(&mut self, panel: synth_panels::Panel) {
        self.go_to(None);
        self.at_panel = Some(panel);
    }

    /// Brings a wave of the synth into view. Show the song afterwards.
    pub fn go_to_wave(&mut self, wave: usize) {
        self.go_to(None);
        self.at_wave = Some(wave);
    }

    /// The wave that "+ Add wave" adds, if the synth shows and has room for another.
    pub fn next_wave(&self) -> Option<usize> {
        let missing = self.waves.iter().position(|there| !there);
        missing.filter(|_| self.is_synth())
    }

    /// "+ Add wave", if the synth shows.
    pub fn add_wave(&self) -> Option<WidgetId> {
        self.now().sounds.as_ref()?.add_wave
    }

    /// Shows another tab of the synth's filter. Returns whether the action asks for that.
    pub fn follow_tab(&mut self, tree: &mut Tree, id: WidgetId, action: &Action) -> bool {
        let synth = &mut self.instruments[self.shown].synth;
        let synth = synth.as_mut();
        synth.is_some_and(|synth| synth.follow_tab(tree, id, action))
    }

    /// Makes the pads agree with the track. Returns whether anything changed.
    fn show_board(&mut self, tree: &mut Tree, track: &Track, no_room: bool) -> bool {
        let area = tree.get_mut::<SoundArea>(self.area);
        let area = area.expect("this widget is the area");
        let mut changed = std::mem::replace(&mut area.pads, self.is_rack) != self.is_rack;
        if !self.is_rack {
            return changed;
        }
        for (place, id) in self.board.pads.into_iter().enumerate() {
            let note = self.bank + place as u8;
            let found = track.pads().find(|(_, pad)| pad.info().note == note);
            let empty = || PadFace {
                can_paste: self.pad_copied,
                ..PadFace::default()
            };
            let face = found.map_or_else(empty, |(id, pad)| {
                let info = pad.info();
                PadFace {
                    name: Some(info.name.clone()),
                    color: info.color,
                    muted: info.muted,
                    solo: self.solo.contains(&id),
                    chosen: self.pad == Some(id) || self.also.contains(&id),
                    several: self.is_several() && (self.pad == Some(id) || self.also.contains(&id)),
                    cut: !info.cut_by.is_empty(),
                    no_room,
                    can_paste: self.pad_copied,
                }
            });
            let widget = tree.get_mut::<crate::pads::DrumPad>(id);
            changed |= widget.expect("this widget is a pad").show(face);
        }
        changed |= self.board.show_range(tree, self.bank);
        changed
    }

    /// Whether the instrument has a card, which "All drums" does not.
    pub fn has_instrument(&self) -> bool {
        !self.is_sound && (!self.is_rack || (self.pad.is_some() && !self.is_several()))
    }

    /// The place in the row of an effect that is counted without the one on notes.
    fn row_place(&self, place: usize) -> usize {
        place + usize::from(self.notes.is_some_and(|notes| notes <= place))
    }

    /// Which card the effect at this place of the row has.
    fn card_place(&self, place: usize) -> usize {
        match self.notes {
            Some(notes) if notes == place => 0,
            notes => self.lead() + place - usize::from(notes.is_some_and(|notes| notes < place)),
        }
    }

    /// How many cards come before the effects that change the sound.
    fn lead(&self) -> usize {
        let first = usize::from(self.notes.is_some())
            + usize::from(self.pad.is_some())
            + usize::from(self.has_instrument());
        first + self.panels.len()
    }

    /// Whether the picture of a pad's own sound comes before the card of the pad. It would be
    /// out of sight after it in a small window.
    fn picture_first(&self) -> bool {
        self.pad.is_some() && self.now().file.is_some()
    }

    /// The card of the effect on notes, and those of the others.
    fn effect_cards(&self) -> (Option<WidgetId>, Vec<WidgetId>) {
        let card = |place: &usize| self.effects[*place].card;
        let row = self.row.iter().enumerate();
        let others = row.filter(|(place, _)| self.notes != Some(*place));
        let notes = self.notes.and_then(|place| self.row.get(place));
        (
            notes.map(card),
            others.map(|(_, place)| card(place)).collect(),
        )
    }

    fn cards_shown(&self) -> Vec<WidgetId> {
        let pad = self.pad.map(|_| self.pad_card.card);
        let instrument = self
            .has_instrument()
            .then(|| self.instruments[self.shown].card);
        let synth = self.now().synth.as_ref();
        let panels = self.panels.iter();
        let panels = panels.filter_map(|panel| Some(synth?.panel(*panel).card));
        let (notes, effects) = self.effect_cards();
        let [first, second] = if self.picture_first() {
            [instrument, pad]
        } else {
            [pad, instrument]
        };
        let first = notes.into_iter().chain(first).chain(second);
        first.chain(panels).chain(effects).collect()
    }

    /// Nothing travels from what was shown before, as for another song.
    pub fn forget_shown(&mut self) {
        self.on_cards = OnCards::default();
        self.reflow.forget();
    }

    /// Slides the cards that have changed places. Call it after each layout. `song` is
    /// `None` while the tab does not show.
    pub fn follow(&mut self, tree: &mut Tree, song: Option<SongId>) {
        let instrument = self
            .has_instrument()
            .then(|| self.instruments[self.shown].card);
        let cards = self.cards_shown().into_iter().map(|card| {
            let effect = self.effects.iter().find(|effect| effect.card == card);
            let key = match effect.and_then(|effect| effect.effect) {
                Some(device) => CardKey::Effect(device),
                // Another instrument takes the same place.
                None if Some(card) == instrument => CardKey::Instrument,
                None => CardKey::Other(card),
            };
            (key, vec![card])
        });
        let add = tree.get::<Chain>(self.chain).and_then(Chain::add_shown);
        let cards = cards
            .chain(add.map(|add| (CardKey::Add, vec![add])))
            .collect();
        // A taller or shorter window moves "+ Add panel" into the row and out of it, which
        // is no reason to slide.
        let context = song.map(|song| (song, self.track, self.pad, add.is_some()));
        self.reflow.follow(tree, context, cards);
    }

    /// Whether the track is a drum rack.
    pub fn is_rack(&self) -> bool {
        self.is_rack
    }

    /// The pad whose cards show.
    pub fn pad(&self) -> Option<PadId> {
        self.pad
    }

    /// The first note of the pads that show.
    pub fn bank(&self) -> u8 {
        self.bank
    }

    /// Where effects go: the pad that shows, or the track.
    pub fn row_chain(&self) -> fq_model::Chain {
        match self.pad {
            Some(id) => fq_model::Chain::Pad(id),
            None => fq_model::Chain::Track(self.track),
        }
    }

    /// The effects of the cards that show.
    pub fn row<'a>(&self, song: &'a Song) -> Vec<(DeviceId, &'a Effect)> {
        let track = song.track(self.track);
        let track = track.filter(|_| !self.is_several());
        track.map_or(Vec::new(), |track| {
            row_of(track, self.pad.and_then(|id| pad_of(track, id)))
        })
    }

    /// Shows a pad's cards, or with `None` those of "All drums". Show the song afterwards.
    pub fn choose_pad(&mut self, pad: Option<PadId>) {
        if (self.pad, self.all_drums) != (pad, pad.is_none()) {
            self.go_to(None);
        }
        (self.pad, self.all_drums) = (pad, pad.is_none());
        self.also.clear();
    }

    /// Whether more than one pad is chosen.
    pub fn is_several(&self) -> bool {
        !self.also.is_empty()
    }

    /// Every pad that is chosen, with the one whose values show first.
    pub fn chosen_pads(&self) -> Vec<PadId> {
        self.pad
            .into_iter()
            .chain(self.also.iter().copied())
            .collect()
    }

    fn pads_of<'a>(&self, track: &'a Track) -> Vec<(PadId, &'a ModelPad)> {
        let pads = self.chosen_pads().into_iter();
        pads.filter_map(|id| Some((id, pad_of(track, id)?)))
            .collect()
    }

    /// Adds a pad to those that are chosen, or takes it from them. One always stays. Show
    /// the song afterwards.
    pub fn toggle_pad(&mut self, id: PadId) {
        if self.pad.is_none() {
            return self.choose_pad(Some(id));
        }
        self.go_to(None);
        if self.pad == Some(id) {
            self.pad = self.also.pop_first().or(self.pad);
        } else if !self.also.remove(&id) {
            self.also.insert(id);
        }
    }

    /// The next change of a dial begins a new movement.
    pub fn forget_start(&mut self) {
        self.start.forget();
    }

    /// Shows other sixteen pads. Show the song afterwards.
    pub fn show_bank(&mut self, bank: u8) {
        self.bank = bank;
    }

    /// The place from the bottom left of a pad that shows, if this widget is one.
    pub fn pad_place(&self, id: WidgetId) -> Option<usize> {
        self.board.pads.iter().position(|pad| *pad == id)
    }

    /// The note of a pad that shows.
    pub fn pad_note(&self, place: usize) -> u8 {
        self.bank + place.min(usize::from(BANK) - 1) as u8
    }

    /// What someone asked of the pad at this place, once.
    pub fn take_asked(&self, tree: &mut Tree, id: WidgetId) -> Option<(usize, Asked)> {
        let place = self.pad_place(id)?;
        let pad = tree.get_mut::<crate::pads::DrumPad>(id)?;
        Some((place, pad.take_asked()?))
    }

    /// The widgets of the card of the pad.
    pub fn pad_card(&self) -> &PadCard {
        &self.pad_card
    }

    /// The button that turns a kit into pads, if it shows.
    #[cfg(test)]
    pub fn turn_tool(&self) -> Option<WidgetId> {
        self.now().turn
    }

    /// The button of the cards' "+ Effect".
    #[cfg(test)]
    pub fn add_button(&self) -> WidgetId {
        self.add
    }

    /// The button of the drum kit's card that makes it into pads, if that card shows.
    pub fn turns_into_pads(&self, id: WidgetId) -> bool {
        self.has_instrument() && !self.is_rack && self.now().turn == Some(id)
    }

    /// Every meter that there is, whether or not it shows.
    fn meters(&self) -> Vec<WidgetId> {
        let instruments = self.instruments.iter().map(|instrument| instrument.meter);
        let effects = self.effects.iter().map(|card| card.meter);
        instruments.chain(effects).collect()
    }

    /// Moves the meters that show, and the pictures of what was heard. `take` gives the
    /// highest level of a device since it was last asked, where `None` is the track's
    /// instrument. `read` gives what an effect heard and did since then, and `pieces` the
    /// pieces of sound that it started. Returns whether anything changed.
    pub fn follow_levels(
        &mut self,
        tree: &mut Tree,
        (now, playing): (Instant, bool),
        mut take: impl FnMut(Option<DeviceId>) -> Peak,
        mut read: impl FnMut(DeviceId) -> Option<Reading>,
        mut pieces: impl FnMut(DeviceId) -> Vec<Piece>,
    ) -> bool {
        let mut changed = false;
        if self.has_instrument() {
            changed |= meter_of(tree, self.now().meter).hear(take(self.pad_device), now);
        }
        for place in &self.row {
            let card = &mut self.effects[*place];
            let Some(effect) = card.effect else { continue };
            changed |= meter_of(tree, card.meter).hear(take(Some(effect)), now);
            if let Some(dimming) = &mut card.dimming {
                let reading = read(effect).filter(|_| card.on);
                changed |= dimming.follow(tree, reading, now);
            }
            let is_heard = card.on && (playing || meter_of(tree, card.meter).is_up());
            // Both pictures ask even while they stand still, so that nothing old is left.
            if let Some(cloud) = card.cloud {
                let (reading, pieces) = (read(effect), pieces(effect));
                let picture = tree.get_mut::<CloudPicture>(cloud);
                let picture = picture.expect("this widget is the picture");
                changed |= match reading.filter(|_| is_heard) {
                    Some(reading) => picture.hear(reading, pieces, now),
                    None => picture.pause(),
                };
            }
            let Some(picture) = card.heard_picture() else {
                continue;
            };
            let reading = read(effect);
            let picture = tree.get_mut::<HistoryPicture>(picture);
            let picture = picture.expect("this widget is the picture");
            match reading.filter(|_| is_heard) {
                Some(reading) => changed |= picture.hear(reading, now),
                None => picture.history.pause(),
            }
            changed |= card.follow_picture(tree);
        }
        changed
    }

    /// Makes Listen, or "Hear what goes", blue on the card of this effect, and on no other. Returns whether that is
    /// a change.
    pub fn set_listening(&mut self, tree: &mut Tree, listening: Option<DeviceId>) -> bool {
        self.effects.iter_mut().fold(false, |changed, card| {
            let on = card.effect.is_some() && card.effect == listening;
            changed | card.set_listening(tree, on)
        })
    }

    /// What a press on a button of a compressor's card, or of Soften S's, asks for, and of
    /// which effect.
    pub fn effect_press(
        &self,
        tree: &Tree,
        id: WidgetId,
        action: &Action,
    ) -> Option<(DeviceId, Press)> {
        let mut cards = self.row.iter().map(|place| &self.effects[*place]);
        cards.find_map(|card| {
            let effect = card.effect?;
            let press = card.press(tree, id, action, effect)?;
            Some((effect, press))
        })
    }

    /// Moves `live`, the sound on the pictures of the filters that are in sight. `rate` is its
    /// sample rate, and `scope` gives what a device sends, where `None` is the track's instrument.
    /// Returns whether anything changed.
    pub fn follow_sound(
        &self,
        live: &mut LiveSound,
        tree: &mut Tree,
        now: Instant,
        rate: f32,
        song: &Song,
        scope: impl FnMut(Option<DeviceId>) -> Option<Arc<Scope>>,
    ) -> bool {
        let sound = self.synth_sound(song);
        let view = sound.map(synth_panels::view);
        let synth = sound.zip(view.as_ref()).map(|(sound, view)| {
            let shown = &self.now().shown;
            let parts = self.synth_parts(sound).into_iter();
            parts.map(move |(widget, part, is_on)| {
                (self.pad_device, widget, part, is_on, shown, view)
            })
        });
        let row = self.row(song);
        let effects = self.row.iter().filter_map(|place| {
            let card = &self.effects[*place];
            let graph = card.panel.as_ref()?.picture;
            let part = Part::Picture(card.shown.picture(graph)?);
            let (_, effect) = row.iter().find(|(id, _)| Some(*id) == card.effect)?;
            let (sound, is_on) = (effect.sound(), effect.is_on());
            Some((card.effect, graph, part, is_on, &card.shown, sound))
        });
        let all = synth.into_iter().flatten().chain(effects);
        let all = all.filter(|(_, widget, ..)| !tree.seen(*widget).is_empty());
        let all = all.map(|(device, widget, part, is_on, shown, sound)| {
            let value = move |id| shown.value(sound, id);
            (device, widget, part, is_on, value)
        });
        let all: Vec<_> = all.collect();
        let in_sight = all
            .iter()
            .map(|(device, widget, part, is_on, value)| InSight {
                device: *device,
                widget: *widget,
                part: *part,
                is_on: *is_on,
                value,
            });
        let in_sight: Vec<_> = in_sight.collect();
        live.follow(tree, now, rate, &in_sight, scope)
    }

    /// Everything of the synth that its sound moves, and whether that does anything.
    fn synth_parts(&self, sound: &Sound) -> Vec<(WidgetId, Part, bool)> {
        let shown = &self.now().shown;
        let Some(synth) = &self.now().synth else {
            return Vec::new();
        };
        let filter = synth_panels::state(synth_panels::Panel::Filter, sound) == State::On;
        let pictures = [
            (synth.filter_page().picture, filter),
            (synth.core.picture, true),
        ];
        let pictures = pictures.into_iter().filter_map(|(graph, is_on)| {
            Some((graph, Part::Picture(shown.picture(graph)?), is_on))
        });
        let waves = (0..synth_panels::WAVE_NAMES.len()).flat_map(|wave| {
            let is_on = synth_panels::wave_state(wave, sound) == State::On;
            [Moved::Tuning(wave), Moved::Fine(wave)].map(|moved| (moved, is_on))
        });
        let dials = std::iter::once((Moved::Cutoff, filter)).chain(waves);
        let dials = dials.filter_map(|(moved, is_on)| {
            let control = shown.find(moved.control())?;
            Some((control.id, Part::Dial(moved), is_on))
        });
        let wave = (synth.wave, Part::Wave, true);
        pictures.chain(dials).chain([wave]).collect()
    }

    /// The sound of the instrument that shows, if it is a synth.
    fn synth_sound<'a>(&self, song: &'a Song) -> Option<&'a Sound> {
        let track = song.track(self.track).filter(|_| self.is_synth())?;
        let pad = self.pad.and_then(|id| pad_of(track, id));
        Some(pad.map_or(track.instrument().1, |pad| pad.instrument().1))
    }

    /// Writes the note above a picture of a sound, where the pointer is or else at the point
    /// that the keyboard has chosen. Returns whether anything changed.
    pub fn name_places(&self, tree: &mut Tree, pointer: Option<[f32; 2]>) -> bool {
        let of_synth = self.now().synth.as_ref().map(|synth| synth.filter_page());
        let of_effects = self.row.iter().map(|place| &self.effects[*place].panel);
        let all = of_synth.into_iter().chain(of_effects.flatten());
        let under = pointer.and_then(|point| Some((tree.hit_test(point)?, point)));
        let keyed = tree.focused().filter(|_| tree.shows_ring());
        let named = all.filter_map(|parts| {
            let graph = tree.get::<Graph>(parts.picture)?;
            let rect = tree.rect(parts.picture);
            let pointed = under.filter(|(id, _)| *id == parts.picture);
            let pointed =
                pointed.map(|(_, [x, _])| graph.along(Size::new(rect.w, rect.h), x - rect.x));
            let keyed = || {
                let place = parts.keys.iter().position(|key| Some(*key) == keyed)?;
                Some(graph.points().get(place)?.at[0])
            };
            let mut shown = std::iter::once(&self.now().shown)
                .chain(self.row.iter().map(|place| &self.effects[*place].shown));
            let picture = shown.find_map(|shown| shown.picture(parts.picture))?;
            let x = pointed.or_else(keyed);
            let name = x.and_then(|x| picture.hertz(x)).map(named_hertz);
            Some((parts.sentence, name))
        });
        let named: Vec<_> = named.collect();
        named.into_iter().fold(false, |changed, (id, name)| {
            let sentence = tree.get_mut::<Sentence>(id);
            let sentence = sentence.expect("this widget is the sentence");
            changed | sentence.name_place(name)
        })
    }

    /// Whether a meter is still falling, or a picture is still dim.
    pub fn levels_move(&self, tree: &Tree) -> bool {
        let mut dimmings = self.effects.iter().filter_map(|card| card.dimming.as_ref());
        if dimmings.any(Dimming::is_dim) {
            return true;
        }
        let meters = self.meters();
        let mut meters = meters.into_iter().filter_map(|id| tree.get::<Level>(id));
        meters.any(Level::is_up)
    }

    /// Puts every meter down, for when the tab does not show. Returns whether that is a
    /// change.
    pub fn rest_levels(&mut self, tree: &mut Tree) -> bool {
        let meters = self.meters().into_iter();
        let rested = meters.fold(false, |changed, id| changed | meter_of(tree, id).rest());
        self.effects
            .iter_mut()
            .fold(rested, |changed, card| changed | card.forget_picture(tree))
    }

    /// Removes the mark from a meter that was pressed. Returns whether it was one.
    pub fn unmark_level(&mut self, tree: &mut Tree, id: WidgetId, action: &Action) -> bool {
        let is_meter = *action == Action::Pressed && self.meters().contains(&id);
        if is_meter {
            meter_of(tree, id).unmark();
        }
        is_meter
    }

    /// Makes Tab follow the order on the screen.
    fn put_in_order(&self, tree: &mut Tree) {
        let (notes, effects) = self.effect_cards();
        let (pad, last) = if self.picture_first() {
            (None, Some(self.pad_card.card))
        } else {
            (Some(self.pad_card.card), None)
        };
        let instruments = self.instruments.iter().map(|instrument| instrument.card);
        let first = notes.into_iter().chain(pad);
        let instruments = first.chain(instruments).chain(last);
        let synths = self.instruments.iter().filter_map(|i| i.synth.as_ref());
        let panels = synths.flat_map(|synth| synth.panels.iter().map(|panel| panel.card));
        let ends = [self.add, self.full, self.add_panel[1]];
        let all = instruments.chain(panels).chain(effects).chain(ends);
        for (index, id) in all.enumerate() {
            // Cards that are not in the track's row are hidden, but keep their place.
            if tree.children(self.chain).get(index) != Some(&id) {
                tree.move_child(id, index);
            }
        }
    }

    fn chain<'a>(&self, tree: &'a mut Tree) -> &'a mut Chain {
        let chain = tree.get_mut::<Chain>(self.chain);
        chain.expect("this widget holds the cards")
    }

    /// Where the chosen effect is on its track.
    fn chosen_place(&self) -> Option<usize> {
        let chosen = self.chosen?;
        let mut row = self.row.iter();
        row.position(|place| self.effects[*place].effect == Some(chosen))
    }

    /// Chooses an effect, or the instrument. Show the song afterwards.
    pub fn choose(&mut self, effect: Option<DeviceId>) {
        (self.chosen, self.at_panel, self.at_wave) = (effect, None, None);
    }

    /// The same, and brings its card into view.
    pub fn go_to(&mut self, effect: Option<DeviceId>) {
        self.choose(effect);
        self.reveal = true;
    }

    /// The effect that was chosen last, or `None` for the instrument.
    pub fn chosen(&self) -> Option<DeviceId> {
        self.chosen
    }

    /// What an action asks for, if it is about the devices and not their controls.
    pub fn asked(&self, tree: &Tree, id: WidgetId, action: &Action) -> Option<Request> {
        match action {
            Action::Chosen(item) if self.add_panel.contains(&id) => return Self::added_by(*item),
            Action::Pressed if self.is_synth() => {
                let map = tree.get::<RouteMap>(self.map);
                if map.is_some_and(|map| map.notes() == id) {
                    return self.notes.map(Request::Show);
                }
                if let Some(place) = map.and_then(|map| map.place_of(id)) {
                    return Some(self.asked_of_map(place));
                }
            }
            _ => {}
        }
        let synth = self.now().synth.as_ref();
        if let Some(asked) = synth.and_then(|synth| synth.asked(id, action)) {
            return Some(asked);
        }
        match action {
            Action::Pressed if self.add_wave() == Some(id) => return Some(Request::AddWave),
            Action::Pressed if id == self.now().name => return Some(Request::ShowInstrument),
            Action::Chosen(item) if id == self.add => return Some(added_from_menu(*item)),
            // It means the same, though nobody can press it.
            Action::Pressed if id == self.full => return Some(Request::Add(EFFECTS[0].1)),
            _ => {}
        }
        let mut row = self.row.iter().enumerate();
        row.find_map(|(place, card)| self.effects[*card].asked(place, id, action))
    }

    /// Follows a card that is dragged by its name. Returns what to do once it is dropped, and
    /// `None` if this is something else.
    pub fn follow_lift(
        &mut self,
        tree: &mut Tree,
        id: WidgetId,
        action: &Action,
    ) -> Option<Option<Request>> {
        let from = self
            .row
            .iter()
            .position(|card| self.effects[*card].name == id)?;
        match *action {
            Action::Lifted(x) => {
                let x = tree.rect(id).x + x - tree.rect(self.chain).x;
                let last = self.lift.map_or_else(Instant::now, |lift| lift.last);
                let card = self.card_place(from);
                self.lift = Some(Lift { card, x, last });
                self.chain(tree).lift(card, x);
                Some(None)
            }
            Action::Dropped(done) => {
                self.lift = None;
                let before = self.chain(tree).drop_it();
                let to = before.filter(|_| done).map(|before| {
                    let is_after = before > self.card_place(from);
                    let to = before.saturating_sub(self.lead() + usize::from(is_after));
                    self.row_place(to)
                });
                Some(to.map(|to| Request::Move(from, to)))
            }
            _ => None,
        }
    }

    /// The place of the effect whose card is dragged by this widget.
    pub fn dragged_place(&self, id: WidgetId) -> Option<usize> {
        let mut row = self.row.iter();
        row.position(|card| self.effects[*card].name == id)
    }

    /// The card is not held over the row any more, so nothing shows where it would go.
    pub fn let_go(&mut self, tree: &mut Tree) {
        self.lift = None;
        self.chain(tree).drop_it();
    }

    /// Whether a card is held where the others have to scroll.
    pub fn is_drifting(&self, tree: &Tree) -> bool {
        self.lift.is_some_and(|lift| {
            let chain = tree.get::<Chain>(self.chain);
            chain.is_some_and(|chain| chain.drift(lift.x, 1.0) != 0.0)
        })
    }

    /// Scrolls while a card is held near a side, even if the pointer rests. Returns whether
    /// anything moved.
    pub fn drift(&mut self, tree: &mut Tree, now: Instant) -> bool {
        let Some(mut lift) = self.lift else {
            return false;
        };
        if !tree.is_dragging() {
            // Whatever was held is gone, such as after an undo.
            self.lift = None;
            return self.chain(tree).drop_it().is_some();
        }
        let passed = now.saturating_duration_since(lift.last).min(LONGEST_FRAME);
        lift.last = now;
        self.lift = Some(lift);
        let chain = self.chain(tree);
        let distance = chain.drift(lift.x, DRIFT * passed.as_secs_f32());
        chain.move_by(distance);
        chain.lift(lift.card, lift.x);
        distance != 0.0
    }

    /// The card for this kind of instrument.
    fn place_for(&mut self, tree: &mut Tree, kind: &str, on_pad: bool) -> usize {
        // Only the sampler is another one on a pad.
        let on_pad = on_pad && kind == sampler::ID;
        let place = |instruments: &[Instrument], kind: Option<&str>| {
            let mut all = instruments.iter();
            all.position(|other| (other.kind.as_deref(), other.on_pad) == (kind, on_pad))
        };
        place(&self.instruments, Some(kind)).unwrap_or_else(|| {
            let device = known_instrument(kind).map(|device| device.descriptor());
            let kind = device.is_some().then_some(kind);
            place(&self.instruments, kind).unwrap_or_else(|| {
                let new = Instrument::new(tree, self.chain, kind, device.as_deref(), on_pad);
                self.instruments.push(new);
                self.instruments.len() - 1
            })
        })
    }

    /// The preset that an action chooses, if it does that.
    pub fn preset_of(&self, id: WidgetId, action: &Action) -> Option<presets::PresetId> {
        let order = &self.now().order;
        let last = order.len().checked_sub(1)?;
        let item = match (self.now().pick(id, action)?, self.item) {
            (Pick::Item(item), _) => item,
            (Pick::Before, Some(item)) => item.checked_sub(1).unwrap_or(last),
            (Pick::Before, None) => last,
            (Pick::After, Some(item)) if item < last => item + 1,
            (Pick::After, _) => 0,
            (Pick::Same, item) => item?,
        };
        self.how.set(Some(How::Chosen));
        Some(self.now().presets[*order.get(item)?].id)
    }

    /// The pitch that an action asks to hear, if it does that. A press on a pad also chooses
    /// its drum, so show the song afterwards.
    pub fn heard(&mut self, id: WidgetId, action: &Action) -> Option<u8> {
        if *action != Action::Pressed {
            return None;
        }
        let now = &mut self.instruments[self.shown];
        if let Some(place) = now.pads.iter().position(|pad| *pad == id) {
            now.drum = place;
        } else if now.hear != Some(id) {
            return None;
        }
        Some(PLACES[now.drum].pitch)
    }

    /// The pads that the pointer went down on or let go of since the last call: the note of
    /// each, and whether it went down.
    pub fn take_pad_holds(&mut self, tree: &mut Tree) -> Vec<(u8, bool)> {
        let mut holds = Vec::new();
        for (place, id) in self.board.pads.into_iter().enumerate() {
            if let Some(pad) = tree.get_mut::<crate::pads::DrumPad>(id) {
                let note = self.bank + place as u8;
                holds.extend(pad.take_holds().into_iter().map(|down| (note, down)));
            }
        }
        for (place, id) in self.instruments[self.shown].pads.iter().enumerate() {
            if let Some(pad) = tree.get_mut::<Pad>(*id) {
                let pitch = PLACES[place].pitch;
                holds.extend(pad.take_holds().into_iter().map(|down| (pitch, down)));
            }
        }
        holds
    }

    /// Whether this is the button that moves a loop to the song's key.
    pub fn is_fit_button(&self, id: WidgetId) -> bool {
        self.now().file.as_ref().is_some_and(|file| file.fit == id)
    }

    /// That button, and whether it shows.
    #[cfg(test)]
    pub fn fit_button(&self, tree: &Tree) -> Option<WidgetId> {
        let file = self.now().file.as_ref()?;
        let card = tree.get::<Card>(self.now().card)?;
        card.header.words.contains(&file.fit).then_some(file.fit)
    }

    /// Whether this is the small button that tries the drum that shows.
    pub fn is_hear_button(&self, id: WidgetId) -> bool {
        self.now().hear == Some(id)
    }

    /// What someone asked of the picture of a sound, once. `None` if this is something else.
    pub fn take_wave(&self, tree: &mut Tree, id: WidgetId) -> Option<Option<waveform::Asked>> {
        let file = self.now().file.as_ref()?;
        if id == file.wave {
            return Some(wave_of(tree, id).take_asked());
        }
        let is_edge = file.edges.contains(&id);
        is_edge.then(|| waveform::take_step(tree, file.wave, id))
    }

    /// Whether this is a button about the instrument's sounds.
    pub fn is_tool(&self, id: WidgetId) -> bool {
        self.replace() == Some(id)
            || self.add_wave() == Some(id)
            || self
                .now()
                .sounds
                .as_ref()
                .is_some_and(|sounds| [sounds.before, sounds.after, sounds.put_back].contains(&id))
    }

    /// The name of the effect at this place, or of the instrument.
    pub fn name(&self, place: Option<usize>) -> WidgetId {
        place.map_or(self.now().name, |place| self.effects[self.row[place]].name)
    }

    pub fn menu(&self, place: usize) -> WidgetId {
        self.effects[self.row[place]].menu
    }

    /// The card of the effect at this place.
    pub fn card(&self, place: usize) -> WidgetId {
        self.effects[self.row[place]].card
    }

    /// Whether the instrument on this track has this preset. A rack takes the drum kits.
    pub fn has_preset(&self, id: presets::PresetId) -> bool {
        if self.is_rack {
            return presets::KITS.iter().any(|kit| kit.id == id);
        }
        self.now().presets.iter().any(|preset| preset.id == id)
    }

    /// The edits that choose a preset. Empty if the instrument does not have it.
    pub fn choose_preset(
        &self,
        id: presets::PresetId,
        (song, track): (&Song, TrackId),
    ) -> Vec<Command> {
        let (device, _) = instrument(song, track);
        let mut places = self.now().order.iter();
        let place = places.find(|place| self.now().presets[**place].id == id);
        place.map_or(Vec::new(), |place| self.now().choose_preset(device, *place))
    }

    /// The dials that a knob can be linked to, and what each means. Those of the chosen
    /// effect come before those of others.
    /// Whether this is a control of a panel or a wave that the synth's sound does not have.
    fn is_taken_out(&self, id: ParameterId) -> bool {
        let mut panels = synth_panels::Panel::ALL.into_iter();
        let mut waves = synth_panels::WAVE_CONTROLS.iter().zip(self.waves);
        self.is_synth()
            && (panels.any(|p| !self.panels.contains(&p) && p.controls().contains(&id))
                || waves.any(|(controls, there)| !there && controls.contains(&id)))
    }

    pub fn knob_targets(&self, song: &Song) -> Vec<(WidgetId, Target)> {
        let mut targets = Vec::new();
        if self.pad.is_some() {
            targets.push((self.pad_card.volume, Target::PadVolume));
            targets.push((self.pad_card.pan, Target::PadPan));
        }
        let first_pad = self.pad.filter(|_| self.is_several());
        let first_pad = first_pad.and_then(|id| song.pad(id));
        if let Some(pad) = first_pad {
            // Several pads share their dials, and those of one pad do not show.
            let kind = pad.kind();
            for control in self.pad_card.shared_dials(kind) {
                let target = Target::Instrument {
                    kind: kind.to_owned(),
                    control: control.parameter.id.0,
                };
                targets.push((control.id, target));
            }
        }
        let mut add = |controls: &mut dyn Iterator<Item = &Control>,
                       device: &dyn Fn(u32) -> Target| {
            let found = controls.map(|control| (control.id, device(control.parameter.id.0)));
            targets.extend(found);
        };
        let instrument = self.now();
        let kind = instrument.kind.as_ref().filter(|_| self.has_instrument());
        if let Some(kind) = kind.filter(|_| first_pad.is_none()) {
            // The synth keeps the dials of the panels and waves that a sound does not have,
            // and a knob must not bring those back or change them unheard.
            let there = |control: &&Control| !self.is_taken_out(control.parameter.id);
            let mut controls = instrument.shown.controls.iter().filter(there);
            add(&mut controls, &|control| Target::Instrument {
                kind: kind.clone(),
                control,
            });
        }
        let cards = self.row.iter().map(|place| &self.effects[*place]);
        let chosen = |card: &&EffectCard| card.effect == self.chosen;
        let (first, others): (Vec<_>, Vec<_>) = cards.partition(chosen);
        for card in first.into_iter().chain(others) {
            let effect = card.effect.and_then(|id| song.effect(id));
            if let Some(effect) = effect {
                add(&mut card.controls().iter(), &|control| Target::Effect {
                    kind: effect.kind().to_owned(),
                    control,
                });
            }
        }
        targets
    }

    /// The edits that an action asks for, in the order to make them. Empty if
    /// the widget is not one of these.
    pub fn respond(
        &mut self,
        id: WidgetId,
        action: &Action,
        (song, track): (&Song, TrackId),
    ) -> Vec<Command> {
        let shown = song.track(track).expect("the chosen track is in the song");
        if let Action::ValueChanged(value) = *action
            && let Some(which) = self.board.kit.iter().position(|dial| *dial == id)
        {
            let mut dials = shown.kit();
            let value = value as f32;
            match which {
                0 => dials.pitch = value,
                1 => dials.length = value,
                _ => dials.punch = value,
            }
            return vec![Command::SetKitDials(track, dials)];
        }
        if self.is_several() {
            let pads = self.pads_of(shown);
            let card = &self.pad_card;
            return card.respond_several(id, action, &pads, &mut self.start);
        }
        let pad = self.pad.and_then(|id| Some((id, pad_of(shown, id)?)));
        if let Some((id_, pad)) = pad
            && let Some(edit) = self.pad_card.respond(id, action, id_, pad.info())
        {
            return vec![edit];
        }
        // Only read by the next look at the sound, which these edits bring about.
        let how = match action {
            Action::Pressed | Action::Chosen(_) => How::Chosen,
            _ => How::Turned,
        };
        self.how.set(Some(how));
        let (device, sound) =
            pad.map_or_else(|| instrument(song, track), |(_, pad)| pad.instrument());
        let presets = self.now().presets;
        let preset = place_of(presets, sound.preset()).map(|place| &presets[place]);
        let usual = |control: &Control| match preset {
            Some(preset) => preset_value(preset, &control.parameter),
            None => control.parameter.default_value(),
        };
        if let Some(synth) = self.now().synth.as_ref().filter(|_| self.has_instrument()) {
            let usual = |id| {
                let parameter = synth_panels::parameter(id);
                let usual = preset.map(|preset| preset_value(preset, parameter));
                usual.unwrap_or(parameter.default_value())
            };
            if let Some(after) = synth.respond(id, action, sound, &self.now().shown, usual) {
                let edits = synth_panels::commands(sound, &after, device);
                if !edits.is_empty() {
                    return edits;
                }
                // The widget may show what was refused, and has to be shown the value again.
                let same = ControlId(WAVE_1.0);
                return vec![Command::SetControl(device, same, sound.control(same))];
            }
        }
        let edits = if self.has_instrument() {
            self.now().shown.respond(id, action, sound, device, usual)
        } else {
            Vec::new()
        };
        if !edits.is_empty() {
            return edits;
        }
        let cards = self.row.iter().map(|place| &self.effects[*place]);
        let mut edits = cards.map(|card| {
            let effect = card
                .effect
                .and_then(|id| Some((song.effect(id)?.sound(), id)));
            effect.map_or(Vec::new(), |effect| card.respond(id, action, effect))
        });
        edits.find(|edits| !edits.is_empty()).unwrap_or_default()
    }

    /// What an action on the points of an equaliser asks for, and which effect that is. `None`
    /// if it is about something else. Show the song afterwards, even if there are no edits.
    pub fn follow_points(
        &mut self,
        tree: &Tree,
        id: WidgetId,
        action: &Action,
        song: &Song,
    ) -> Option<(DeviceId, Followed)> {
        self.row.iter().find_map(|place| {
            let card = &mut self.effects[*place];
            let effect = card.effect?;
            let sound = song.effect(effect)?.sound();
            let followed = card.follow_points(tree, id, action, (sound, effect))?;
            Some((effect, followed))
        })
    }

    /// Which point of this effect is chosen, counted from 0. `None` if it is no equaliser that
    /// shows.
    pub fn chosen_point(&self, effect: DeviceId) -> Option<Option<usize>> {
        let mut cards = self.row.iter().map(|place| &self.effects[*place]);
        let card = cards.find(|card| card.effect == Some(effect))?;
        Some(card.points.as_ref()?.chosen())
    }

    /// What has the keyboard after a point of this equaliser was added, chosen or taken away.
    pub fn point_focus(&self, effect: DeviceId) -> Option<WidgetId> {
        let mut cards = self.row.iter().map(|place| &self.effects[*place]);
        let card = cards.find(|card| card.effect == Some(effect))?;
        // The menu can add another.
        Some(card.points.as_ref()?.focus().unwrap_or(card.menu))
    }

    /// Whether the widget is in the card of an effect.
    pub fn is_in_effect(&self, id: WidgetId) -> bool {
        let mut cards = self.row.iter().map(|place| &self.effects[*place]);
        cards.any(|card| {
            let types = card.points.as_ref().map(|points| &points.parts);
            let types = types.or(card.panel.as_ref());
            card.list == Some(id)
                || card.controls().iter().any(|control| control.id == id)
                || types.is_some_and(|panel| panel.types.contains(&id))
        })
    }
}

impl Instrument {
    /// Adds every widget below `parent`, in the order that Tab follows. Without a `device`,
    /// says that there is none.
    fn new(
        tree: &mut Tree,
        parent: WidgetId,
        kind: Option<&str>,
        device: Option<&DeviceDescriptor>,
        on_pad: bool,
    ) -> Self {
        let id = tree.add(parent, Card::default());
        let title = device.map_or("Unknown instrument".into(), |device| {
            device.name.to_string()
        });
        let name = tree.add(id, Name::new(&title));
        let presets = kind.map_or(&[][..], presets::of);
        let order = preset_order(presets);
        let sounds = (!order.is_empty()).then(|| {
            let mut tool = |face, label| tree.add(id, Tool::new(face, label));
            let before = tool(Face::Before, "The sound before");
            let list = MenuButton::choice(UNKNOWN_SOUND, preset_items(presets, &order), None);
            let list = tree.add(id, list);
            let mut tool = |face, label| tree.add(id, Tool::new(face, label));
            SoundTools {
                list,
                before,
                after: tool(Face::After, "The sound after"),
                add_wave: (kind == Some(Track::SYNTH)).then(|| tool(Face::Word, ADD_WAVE)),
                put_back: tool(Face::Word, PUT_BACK),
            }
        });
        let file = (kind == Some(sampler::ID)).then(|| {
            let name = tree.add(id, FileName::default());
            let about = tree.add(id, Label::new(""));
            // Before "Replace", which is at its right, so that Tab goes that way too.
            let fit = tree.add(id, Tool::new(Face::Word, FIT));
            let replace = tree.add(id, Tool::new(Face::Word, REPLACE));
            let (wave, edges) = Waveform::add(tree, id);
            FileTools {
                name,
                about,
                fit,
                replace,
                wave,
                edges,
                message: tree.add(id, Label::new("")),
                hidden: None,
            }
        });
        let recorded = (kind == Some(Track::RECORDED)).then(|| {
            [
                tree.add(id, FileName::default()),
                tree.add(id, Label::new("")),
            ]
        });
        let mut instrument = Self {
            kind: kind.map(Into::into),
            on_pad,
            card: id,
            name,
            // Added last, so that Tab reaches it after the controls.
            meter: id,
            synth: None,
            sounds,
            pads: Vec::new(),
            hear: None,
            turn: None,
            file,
            recorded,
            drum: 0,
            shown: Shown::default(),
            presets,
            order,
        };
        if kind == Some(drum_kit::ID) {
            instrument.turn = Some(tree.add(id, Tool::new(Face::Word, TURN)));
        }
        let body = match device {
            None => Body::Message(tree.add(id, Label::new(UNKNOWN))),
            Some(device) if kind == Some(drum_kit::ID) => instrument.add_drums(tree, device),
            Some(_) if kind == Some(Track::SYNTH) => {
                let (synth, body) = SynthCards::new(tree, parent, id, &mut instrument.shown);
                instrument.synth = Some(Box::new(synth));
                body
            }
            Some(device) => instrument.add_controls(tree, device),
        };
        let (sounds, file) = (instrument.sounds.as_ref(), instrument.file.as_ref());
        let header = Header {
            name: Some(name),
            sounds: sounds.map(|sounds| [sounds.before, sounds.list, sounds.after]),
            wave: instrument.synth.as_ref().map(|synth| synth.wave),
            file: file.map(|file| [file.name, file.about]).or(recorded),
            words: file.iter().map(|file| file.replace).collect(),
            ..Header::default()
        };
        instrument.meter = tree.add(id, Level::default());
        let widget = card(tree, id);
        (widget.header, widget.body) = (header, body);
        widget.wide = file.map(|_| waveform::WIDTH);
        widget.meter = Some(instrument.meter);
        instrument
    }

    /// The main controls, and the rest in groups.
    fn add_controls(&mut self, tree: &mut Tree, device: &DeviceDescriptor) -> Body {
        let id = self.card;
        // The main dials come first, wherever the device lists them. One drum has so few
        // that all of them are main ones.
        let one_drum = self.kind.as_deref().and_then(rack::drum_of).is_some();
        // A pad has only one note and ignores the pitch wheel, so there Own pitch would do the
        // same as Tune, and Bend range nothing.
        let unused = [ParameterId(OWN_PITCH.0), BEND_RANGE];
        let used = device.parameters.iter();
        let used = used.filter(|p| !(self.on_pad && unused.contains(&p.id)));
        let (first, rest): (Vec<_>, Vec<_>) = used.partition(|p| p.main || one_drum);
        let mut cells = Vec::new();
        for parameter in first {
            let (cell, control) = Cell::main(tree, id, &device.id, parameter, &parameter.name);
            self.shown.controls.push(control);
            cells.push(cell);
        }
        let mut blocks: Vec<Block> = Vec::new();
        let mut group = None;
        for parameter in rest {
            if group != Some(&parameter.group) {
                group = Some(&parameter.group);
                let name = tree.add(id, Label::heading(parameter.group.clone()));
                let cells = Vec::new();
                blocks.push(Block { name, cells });
            }
            let (cell, control) = Cell::new(tree, id, &device.id, parameter);
            self.shown.controls.push(control);
            let block = blocks.last_mut().expect("a block was just added");
            block.cells.push(cell);
        }
        Body::Controls {
            pictures: self.file.iter().map(|file| file.wave).collect(),
            cells,
            blocks,
            more: true,
        }
    }

    /// A pad for each drum. Its main control is its level, and the rest are in a group with
    /// its name.
    fn add_drums(&mut self, tree: &mut Tree, device: &DeviceDescriptor) -> Body {
        let id = self.card;
        self.pads = PLACES
            .iter()
            .map(|place| tree.add(id, Pad::new(place.name)))
            .collect();
        self.shown.hits = vec![(Vec::new(), Shape::default()); PLACES.len()];
        let hear = tree.add(id, Tool::new(Face::Hear, "Play the drum"));
        self.hear = Some(hear);
        let picture = self.shown.add_picture(tree, id, Picture::Drum(0));
        let (mut names, mut cells) = (Vec::new(), Vec::new());
        for place in &PLACES {
            names.push(tree.add(id, Label::value(place.name)));
            let mut own = Vec::new();
            let all = device.parameters.iter();
            for main in all.clone().filter(|p| p.main && p.name == place.name) {
                // Its part of the card has its name already. "Levels" holds each drum's level.
                let label = main.group.strip_suffix('s').unwrap_or(&main.group);
                let (cell, control) = Cell::main(tree, id, &device.id, main, label);
                self.shown.controls.push(control);
                own.push(cell);
            }
            for parameter in all.filter(|p| !p.main && p.group == place.name) {
                let (cell, control) = Cell::new(tree, id, &device.id, parameter);
                self.shown.controls.push(control);
                own.push(cell);
            }
            cells.push(own);
        }
        Body::Drums(Box::new(Drums {
            pads: self.pads.clone(),
            picture,
            names,
            cells,
            hear,
            chosen: 0,
        }))
    }

    /// Makes the card agree with the sound. Returns where that is in the list, and whether
    /// anything changed.
    fn show(
        &mut self,
        tree: &mut Tree,
        sound: &Sound,
        color: u8,
        travel: bool,
    ) -> (Option<usize>, bool) {
        let mut changed = false;
        if let Body::Drums(drums) = &mut card(tree, self.card).body {
            changed |= std::mem::replace(&mut drums.chosen, self.drum) != self.drum;
            for (_, picture) in &mut self.shown.pictures {
                *picture = Picture::Drum(self.drum);
            }
        }
        if let Some(synth) = &mut self.synth {
            let view = synth_panels::view(sound);
            changed |= self.shown.show(tree, &view, color, travel);
            changed |= synth.show(tree, (sound, &view), color, &self.shown);
        } else {
            changed |= self.shown.show(tree, sound, color, travel);
        }
        for (place, pad) in self.pads.iter().enumerate() {
            let shape = Drawing::Wave(self.shown.hits[place].1.levels.clone());
            let pad = tree.get_mut::<Pad>(*pad).expect("this widget is a pad");
            changed |= pad.show(color, shape, place == self.drum);
        }
        let Some(sounds) = &self.sounds else {
            return (None, changed);
        };
        let turn = self.turn;

        let place = place_of(self.presets, sound.preset());
        let item = place.and_then(|place| self.order.iter().position(|p| *p == place));
        let list = tree.get_mut::<MenuButton>(sounds.list);
        let list = list.expect("this widget is a list");
        if list.chosen() != item {
            list.set_chosen(item);
            changed = true;
        }
        let differs = place.is_some_and(|place| {
            let mut controls = self.shown.controls.iter();
            controls.any(|control| {
                preset_value(&self.presets[place], &control.parameter) != control.value(sound)
            })
        });
        let mut words = Vec::new();
        if let Some(id) = sounds.add_wave {
            let is_full = synth_panels::next_wave(sound).is_none();
            let tool = tree.get_mut::<Tool>(id).expect("this widget is a tool");
            changed |= tool.refuse(is_full.then_some(FULL_OF_WAVES));
            words.push(id);
        }
        words.extend(differs.then_some(sounds.put_back));
        words.extend(turn);
        let widget = card(tree, self.card);
        if widget.header.words != words {
            widget.header.words = words;
            changed = true;
        }
        (item, changed)
    }

    /// Makes the card of a sampler agree with its sound file. Returns whether anything changed.
    fn show_file(
        &mut self,
        tree: &mut Tree,
        part: Option<(DeviceId, &Zone)>,
        (controls, color): (&Sound, u8),
        heard: Heard,
    ) -> bool {
        let Some(file) = &mut self.file else {
            return false;
        };
        let mut changed = false;
        let sound = part.map(|(_, zone)| &zone.sound);
        if let Some(name) = tree.get_mut::<FileName>(file.name) {
            changed |= name.show(sound.map_or(NO_SOUND, |sound| &sound.name));
        }
        let about = sound.map_or(String::new(), |sound| about_file(sound, heard.stereo));
        let about = if heard.misfit {
            NO_LONGER_FITS.to_owned()
        } else {
            about
        };
        let words = &mut card(tree, self.card).header.words;
        let mut wanted = vec![file.replace];
        if heard.misfit {
            wanted.insert(0, file.fit);
        }
        if *words != wanted {
            *words = wanted;
            changed = true;
        }
        let message = heard.trouble.map_or(String::new(), |trouble| {
            let word = trouble.word();
            format!("This sound is {word}. Drop the file here to bring it back.")
        });
        for (id, text) in [(file.about, about), (file.message, message)] {
            if let Some(label) = tree.get_mut::<Label>(id) {
                changed |= label.set(&text);
            }
        }
        if heard.trouble.is_some() != file.hidden.is_some() {
            let body = file.hidden.take();
            let is_hidden = body.is_none();
            let next = body.unwrap_or(Body::Message(file.message));
            let last = std::mem::replace(&mut card(tree, self.card).body, next);
            file.hidden = is_hidden.then_some(last);
            changed = true;
        }
        // With Hit, a sound always plays to its end.
        let is_hit = self.shown.value(controls, ParameterId(PLAY.0)) == 0.0;
        for id in [FADE_OUT, LOOP]
            .iter()
            .filter_map(|id| self.shown.find(*id))
        {
            changed |= id.set_faint(tree, is_hit);
        }
        let loops = !is_hit && self.shown.value(controls, LOOP) != 0.0;
        changed |= wave_of(tree, file.wave).show(part, heard.sound, loops, color);
        changed
    }

    /// Makes the card of a recorded instrument say what it is, and whether its recordings are
    /// ready. Returns whether anything changed.
    fn show_recorded(
        &self,
        tree: &mut Tree,
        recorded: &Recorded,
        heard: impl Fn(&str) -> Heard,
    ) -> bool {
        let Some([name, about]) = self.recorded else {
            return false;
        };
        let all = recorded.recordings.iter().map(|r| heard(&r.sound.file));
        let (mut lost, mut is_loading) = (0, false);
        for heard in all {
            lost += usize::from(heard.trouble.is_some());
            is_loading |= heard.trouble.is_none() && heard.stereo.is_none();
        }
        let text = match lost {
            _ if is_loading => LOADING.to_owned(),
            0 => String::new(),
            _ => format!("{} missing or damaged", recordings(lost)),
        };
        let mut changed = false;
        if let Some(name) = tree.get_mut::<FileName>(name) {
            changed |= name.show(&recorded.name);
        }
        if let Some(about) = tree.get_mut::<Label>(about) {
            changed |= about.set(&text);
        }
        changed
    }

    /// The sound that an action asks for, if it does that.
    fn pick(&self, id: WidgetId, action: &Action) -> Option<Pick> {
        let sounds = self.sounds.as_ref()?;
        match *action {
            Action::Chosen(item) if id == sounds.list => Some(Pick::Item(item)),
            Action::Pressed if id == sounds.before => Some(Pick::Before),
            Action::Pressed if id == sounds.after => Some(Pick::After),
            Action::Pressed if id == sounds.put_back => Some(Pick::Same),
            _ => None,
        }
    }

    /// Everything the preset does not list goes back to its default. That goes
    /// first, so that a song full of values has room for the preset's.
    fn choose_preset(&self, synth: DeviceId, place: usize) -> Vec<Command> {
        let preset = &self.presets[place];
        let listed = |id| preset.values.iter().any(|(other, _)| *other == id);
        let ids = self.shown.controls.iter();
        let ids = ids.map(|control| control.parameter.id);
        let clear = ids.filter(|id| !listed(*id)).map(|id| (id, None));
        let set = preset.values.iter().map(|(id, value)| (*id, Some(*value)));
        let edits = clear.chain(set);
        let edits = edits.map(|(id, value)| Command::SetControl(synth, ControlId(id.0), value));
        let name = Command::SetPreset(synth, (place > 0).then_some(PresetId(preset.id.0)));
        edits.chain([name]).collect()
    }
}

/// Such as "0.4 s stereo".
fn about_file(sound: &SoundFile, stereo: Option<bool>) -> String {
    let seconds = sound.frames as f64 / f64::from(sound.sample_rate.max(1));
    let length = if seconds < 0.095 {
        format!("{:.2} s", seconds.max(0.01))
    } else if seconds < 59.95 {
        format!("{seconds:.1} s")
    } else {
        let seconds = seconds.round() as u64;
        format!("{} min {} s", seconds / 60, seconds % 60)
    };
    match stereo {
        None => length,
        Some(true) => format!("{length} stereo"),
        Some(false) => format!("{length} mono"),
    }
}

/// What a track plays, in a few words: its preset, or else its instrument.
pub fn sound_name(track: &Track) -> String {
    if track.is_sound() {
        return "Sound".into();
    }
    if track.kind() == Track::RACK {
        let kit = rack::kit_of(track);
        let kit = kit.and_then(|id| presets::KITS.iter().find(|kit| kit.id == id));
        return kit.map_or("Pads".into(), |kit| kit.name.into());
    }
    if let Some(recorded) = track.recorded() {
        return recorded.name.clone();
    }
    let presets = presets::of(track.kind());
    if !presets.is_empty() {
        let place = place_of(presets, track.instrument().1.preset());
        return place
            .map_or(UNKNOWN_SOUND, |place| presets[place].name)
            .into();
    }
    known_instrument(track.kind()).map_or("Unknown instrument".into(), |device| {
        device.descriptor().name.to_string()
    })
}

fn pad_of(track: &Track, id: PadId) -> Option<&ModelPad> {
    let mut pads = track.pads();
    pads.find(|(other, _)| *other == id).map(|(_, pad)| pad)
}

/// The effects of a pad, or of the whole track.
fn row_of<'a>(track: &'a Track, pad: Option<&'a ModelPad>) -> Vec<(DeviceId, &'a Effect)> {
    match pad {
        Some(pad) => pad.effects().collect(),
        None => track.effects().collect(),
    }
}

/// The instrument that the panel shows.
fn instrument(song: &Song, track: TrackId) -> (DeviceId, &Sound) {
    let track = song.track(track).map(Track::instrument);
    track.expect("the chosen track is in the song")
}

/// The preset's place in its instrument's list, if this version has it.
fn place_of(presets: &[Preset], preset: Option<PresetId>) -> Option<usize> {
    match preset {
        Some(id) => presets.iter().position(|preset| preset.id.0 == id.0),
        None => (!presets.is_empty()).then_some(0),
    }
}

fn preset_value(preset: &Preset, parameter: &ParameterDescriptor) -> f32 {
    let mut values = preset.values.iter();
    let value = values.find(|(id, _)| *id == parameter.id);
    value.map_or(parameter.default_value(), |(_, value)| *value)
}

/// Places in the list, in the order of their categories.
fn preset_order(presets: &[Preset]) -> Vec<usize> {
    let mut order: Vec<_> = (0..presets.len()).collect();
    order.sort_by_key(|place| presets[*place].category);
    order
}

fn preset_items(presets: &[Preset], order: &[usize]) -> Vec<MenuItem> {
    let mut last = None;
    let items = order.iter().map(|place| {
        let Preset { name, category, .. } = &presets[*place];
        let item = MenuItem::new(format!("{}: {name}", category.name()));
        match last.replace(*category) {
            Some(last) if last != *category => item.line_above(),
            _ => item,
        }
    });
    items.collect()
}

/// What an effect of this type is called after a synth.
fn name_after_synth(kind: &str) -> &'static str {
    if kind == filter::ID {
        return effect_row::TRACK_FILTER;
    }
    let found = EFFECTS.iter().find(|(_, other)| *other == kind);
    found.map_or("", |(name, _)| name)
}

/// The pads at the left, if the track has them, and the cards in the rest. The cards of a synth
/// have a map above them, if there is room.
struct SoundArea {
    /// The board of pads, the map and the chain of cards.
    parts: [WidgetId; 3],
    pads: bool,
    has_map: bool,
    /// Whether the last layout had the map, for the chain.
    map_shows: Rc<Flag<bool>>,
}

/// The width of the pads in a narrow panel, and in a wide one.
const PADS: [f32; 2] = [200.0, 260.0];
const WIDE: f32 = 900.0;

impl Widget for SoundArea {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        let [board, map, chain] = self.parts;
        let (mut left, mut top) = (0.0, 0.0);
        if self.pads {
            left = PADS[usize::from(max.w >= WIDE)].min(max.w);
            ctx.layout_child(board, Size::new(left, max.h));
            ctx.place_child(board, 0.0, 0.0);
        }
        let map_shows = self.has_map && max.h >= route_map::LEAST_ROOM;
        self.map_shows.set(map_shows);
        if map_shows {
            top = route_map::HEIGHT;
            ctx.layout_child(map, Size::new(max.w - left, top));
            ctx.place_child(map, left, 0.0);
        }
        ctx.layout_child(chain, Size::new(max.w - left, max.h - top));
        ctx.place_child(chain, left, top);
        max
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::GenericContainer);
    }
}

#[cfg(test)]
impl SoundPanel {
    /// The picture of a sampler's sound, and its edges for the keyboard.
    pub fn wave(&self) -> (WidgetId, [WidgetId; 4]) {
        let file = self.now().file.as_ref().unwrap();
        (file.wave, file.edges)
    }

    /// What the card of a recorded instrument says beside its name.
    pub fn recorded_state<'a>(&self, tree: &'a Tree) -> &'a str {
        let [_, about] = self.now().recorded.unwrap();
        tree.get::<Label>(about).unwrap().text()
    }

    /// The list of sounds.
    pub fn presets(&self) -> WidgetId {
        self.now().sounds.as_ref().unwrap().list
    }

    /// The buttons for the sound before and after.
    pub fn steps(&self) -> [WidgetId; 2] {
        let sounds = self.now().sounds.as_ref().unwrap();
        [sounds.before, sounds.after]
    }

    pub fn put_back(&self) -> WidgetId {
        self.now().sounds.as_ref().unwrap().put_back
    }

    /// The cards of the synth.
    pub fn synth(&self) -> &SynthCards {
        self.now().synth.as_ref().unwrap()
    }

    /// The map above the cards of a synth.
    pub fn map(&self) -> WidgetId {
        self.map
    }

    pub fn pads(&self) -> &[WidgetId] {
        &self.now().pads
    }

    /// The button that plays the chosen drum.
    pub fn hear(&self) -> WidgetId {
        self.now().hear.unwrap()
    }

    /// The instrument's pictures.
    pub fn pictures(&self) -> Vec<WidgetId> {
        let pictures = self.now().shown.pictures.iter();
        pictures.map(|(id, _)| *id).collect()
    }

    /// The name, switch and menu of the effect at this place, if there is one.
    pub fn slot(&self, place: usize) -> Option<[WidgetId; 3]> {
        let card = &self.effects[*self.row.get(place)?];
        Some([card.name, card.switch, card.menu])
    }

    /// The widgets of the panel of the effect at this place, if it has one.
    #[cfg(test)]
    pub fn filter(&self, place: usize) -> Option<crate::filter_panel::Parts> {
        let card = &self.effects[*self.row.get(place)?];
        let points = card.points.as_ref().map(|points| points.parts.clone());
        card.panel.clone().or(points)
    }

    /// The widgets of the compressor at this place.
    pub fn compressor(&self, place: usize) -> crate::compressor_panel::Parts {
        self.effects[self.row[place]].compressor.clone().unwrap()
    }

    /// The widgets of the limiter at this place.
    #[cfg(test)]
    pub fn limiter(&self, place: usize) -> crate::limiter_panel::Parts {
        self.effects[self.row[place]].limiter.clone().unwrap()
    }

    /// The widgets of the Soften S at this place.
    #[cfg(test)]
    pub fn soften(&self, place: usize) -> crate::soften_panel::Parts {
        self.effects[self.row[place]].soften.clone().unwrap()
    }

    /// The picture of the cloud at this place.
    pub fn cloud(&self, place: usize) -> WidgetId {
        self.effects[self.row[place]].cloud.unwrap()
    }

    /// Whether the picture of the effect at this place is dimmed.
    #[cfg(test)]
    pub fn is_dim(&self, place: usize) -> bool {
        let dimming = self.effects[self.row[place]].dimming.as_ref();
        dimming.is_some_and(Dimming::is_dim)
    }

    /// Each picture of the effect at this place, and what the keyboard moves in it.
    #[cfg(test)]
    pub fn point_keys(&self, place: usize) -> Vec<(WidgetId, Vec<WidgetId>)> {
        let shown = &self.effects[self.row[place]].shown;
        let pictures = shown.pictures.iter();
        pictures.map(|(id, _)| (*id, shown.keys_of(*id))).collect()
    }

    /// The ready-made settings of the effect at this place.
    pub fn settings(&self, place: usize) -> WidgetId {
        self.effects[self.row[place]].list.unwrap()
    }

    /// The meter of the effect at this place, or of the instrument.
    pub fn meter(&self, place: Option<usize>) -> WidgetId {
        place.map_or(self.now().meter, |place| {
            self.effects[self.row[place]].meter
        })
    }

    /// The cards that show, from left to right.
    pub fn cards(&self) -> Vec<WidgetId> {
        let effects = self.row.iter().map(|place| self.effects[*place].card);
        std::iter::once(self.now().card).chain(effects).collect()
    }

    /// "+ Add panel" on the map of a synth, and after its last card in a low panel.
    pub fn add_panel(&self) -> [WidgetId; 2] {
        self.add_panel
    }

    /// "+ Effect", and what is in its place when there is no room for more.
    pub fn add(&self) -> [WidgetId; 2] {
        [self.add, self.full]
    }

    /// What a name says, and whether it is as strong as when the effect is on.
    pub fn shown_name(&self, tree: &Tree, place: Option<usize>) -> (String, bool) {
        let name = tree.get::<Name>(self.name(place)).unwrap();
        (name.text.clone(), name.on)
    }

    /// Why there are no controls, if the card says so.
    pub fn message(&self, tree: &Tree) -> Option<String> {
        match tree.get::<Card>(self.now().card)?.body {
            Body::Message(id) => Some(tree.get::<Label>(id)?.text().into()),
            _ => None,
        }
    }

    /// The name of the sampler's file, and what is said about it.
    pub fn file(&self) -> Option<[WidgetId; 2]> {
        let file = self.now().file.as_ref()?;
        Some([file.name, file.about])
    }

    /// The lists of values among the controls, and each effect's ready-made settings.
    pub fn value_lists(&self) -> Vec<WidgetId> {
        let is_list = |control: &&Control| crate::control::dial_range(&control.parameter).is_none();
        let effects = self.effects.iter().flat_map(EffectCard::controls);
        let lists = self.now().shown.controls.iter().chain(effects);
        let settings = self.effects.iter().filter_map(|card| card.list);
        let lists = lists.filter(is_list).map(|control| control.id);
        lists.chain(settings).collect()
    }

    /// Every control's widget, and what it is for. These are those of the chosen device.
    pub fn controls(&self) -> impl Iterator<Item = (WidgetId, &ParameterDescriptor)> {
        let effect = self.chosen_card().map(EffectCard::controls);
        let controls = effect.unwrap_or(&self.now().shown.controls);
        // The card itself stands for what has no dial or list.
        let card = self.now().card;
        // Only the chosen point of an equaliser has dials.
        let points = self.chosen_card().and_then(|card| card.points.as_ref());
        let shows = move |id| points.is_none_or(|points| points.parts.dials.contains(&id));
        let controls = controls.iter().filter(move |c| c.id != card && shows(c.id));
        controls.map(|c| (c.id, &c.parameter))
    }

    /// What the keyboard moves first in a picture of the instrument or of an effect.
    pub fn first_key(&self, picture: WidgetId) -> WidgetId {
        let effects = self.effects.iter().map(|card| &card.shown);
        let mut all = std::iter::once(&self.now().shown).chain(effects);
        all.find_map(|shown| shown.keys_of(picture).first().copied())
            .unwrap()
    }

    /// The wave that the synth makes now.
    pub fn wave_now(&self) -> WidgetId {
        self.now().synth.as_ref().unwrap().wave
    }

    /// The dial of something that moves during a note.
    pub fn moved(&self, moved: Moved) -> WidgetId {
        self.now().shown.find(moved.control()).unwrap().id
    }

    /// The tabs of the synth's filter.
    pub fn filter_tabs(&self) -> WidgetId {
        self.now()
            .synth
            .as_ref()
            .unwrap()
            .filter_page()
            .tabs
            .unwrap()
    }

    /// The widget of a picture of the instrument.
    pub fn picture(&self, picture: Picture) -> WidgetId {
        let mut pictures = self.now().shown.pictures.iter();
        pictures.find(|(_, other)| *other == picture).unwrap().0
    }

    /// Adds an effect of this type: the button, and the place in its list.
    pub fn adds(&self, kind: &str) -> (WidgetId, usize) {
        let is_it = |found: Option<Request>| matches!(found, Some(Request::Add(k)) if k == kind);
        if self.is_synth() {
            let item = (0..40).find(|item| is_it(Self::added_by(*item)));
            return (self.add_panel[0], item.unwrap());
        }
        let item = EFFECTS.iter().position(|(_, other)| *other == kind);
        (self.add, item.unwrap())
    }

    /// Where a preset is in the list.
    pub fn item(&self, place: usize) -> usize {
        self.now().order.iter().position(|p| *p == place).unwrap()
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use fq_devices::{controls::*, drum_kit, echo, presets::KITS, synth::Synth};
    use fq_engine::device::{Device, ParameterId, ParameterKind};
    use fq_gfx::{Primitive, Rect, Scene, TextSystem};
    use fq_model::{Chain, Effect};
    use fq_ui::{
        accesskit,
        dial::Dial,
        slider::Slider,
        tree::{Event, Key, LayoutCtx, Modifiers, Services, Size, Widget},
    };

    use fq_devices::presets::PRESETS;

    use super::*;
    use crate::{
        card::Switch, filter_panel::TypeButton, keys::tests::NoClipboard, synth_panels::Panel,
        wave_button::WaveButton,
    };

    /// The panel's room in the smallest window, and at 1280 × 800.
    const SMALL: Size = Size::new(640.0, 264.0);
    const LARGE: Size = Size::new(1_280.0, 512.0);

    const SYNTH: DeviceId = DeviceId::new(0);

    fn control(id: ParameterId, value: Option<f32>) -> Command {
        Command::SetControl(SYNTH, ControlId(id.0), value)
    }

    /// The panel alone, following the first track of a song.
    struct Test {
        tree: Tree,
        panel: SoundPanel,
        text: TextSystem,
        size: Size,
        song: Song,
    }

    impl Test {
        fn new(size: Size) -> Self {
            Self::with(size, Track::SYNTH)
        }

        /// The first track has this instrument.
        fn with(size: Size, kind: &str) -> Self {
            let mut tree = Tree::new(Frame);
            let root = tree.root();
            let song = Song::default();
            let (id, track) = song.tracks().next().unwrap();
            let track = track.clone().with_kind(kind);
            let song = Song::with_track(id, track).unwrap();
            let panel = SoundPanel::new(&mut tree, root, &song, TrackId::new(0));
            let mut test = Self {
                tree,
                panel,
                text: TextSystem::default(),
                size,
                song,
            };
            test.show();
            test
        }

        fn show(&mut self) -> bool {
            let changed = self
                .panel
                .show(&mut self.tree, &self.song, TrackId::new(0), |_| {
                    Heard::default()
                });
            self.tree.layout(self.size, &mut self.text);
            changed
        }

        /// Does what a widget would ask for. Returns the edits.
        fn act(&mut self, id: WidgetId, action: Action) -> Vec<Command> {
            let place = (&self.song, TrackId::new(0));
            let edits = if let Some(preset) = self.panel.preset_of(id, &action) {
                self.panel.choose_preset(preset, place)
            } else if let Some(asked) = self.panel.asked(&self.tree, id, &action) {
                self.panel.panel_edits(asked, place)
            } else {
                self.panel.respond(id, &action, place)
            };
            for edit in &edits {
                self.song.apply(edit.clone()).unwrap();
            }
            self.show();
            edits
        }

        fn set(&mut self, id: u32, value: f32) {
            let set = control(ParameterId(id), Some(value));
            self.song.apply(set).unwrap();
        }

        fn name(&mut self, preset: PresetId) {
            let name = Command::SetPreset(SYNTH, Some(preset));
            self.song.apply(name).unwrap();
        }

        /// Adds every panel of the synth.
        fn with_panels(mut self) -> Self {
            for panel in synth_panels::Panel::ALL {
                self.ask(Request::AddPanel(panel));
            }
            self
        }

        fn ask(&mut self, asked: Request) -> Vec<Command> {
            let edits = self.panel.panel_edits(asked, (&self.song, TrackId::new(0)));
            for edit in &edits {
                self.song.apply(edit.clone()).unwrap();
            }
            self.show();
            edits
        }

        /// Shows this tab of the synth's filter.
        fn show_tab(&mut self, page: usize) {
            let tabs = self.panel.synth().tabs;
            let action = Action::Selected(page);
            assert!(self.panel.follow_tab(&mut self.tree, tabs, &action));
            self.tree.layout(self.size, &mut self.text);
        }

        fn choose_preset(&mut self, place: usize) -> Vec<Command> {
            self.act(self.panel.presets(), Action::Chosen(self.panel.item(place)))
        }

        fn control(&self, id: ParameterId) -> WidgetId {
            let mut controls = self.panel.now().shown.controls.iter();
            controls.find(|c| c.parameter.id == id).unwrap().id
        }

        fn dial(&self, id: ParameterId) -> f64 {
            self.tree.get::<Dial>(self.control(id)).unwrap().value()
        }

        fn says_changed(&self) -> bool {
            self.is_drawn(self.panel.put_back())
        }

        /// Whether a widget is in the last layout, even if it is scrolled out of view.
        fn is_drawn(&self, id: WidgetId) -> bool {
            card_of(&self.tree, self.panel.now().card)
                .header
                .words
                .contains(&id)
        }

        /// Gives the track this many echoes, and shows the controls of the last.
        fn with_echoes(mut self, count: u64) -> Self {
            for place in 0..count {
                let echo = Box::new(Effect::new(echo::ID));
                let id = DeviceId::new(100 + place);
                let add =
                    Command::AddEffect(Chain::Track(TrackId::new(0)), id, place as usize, echo);
                self.song.apply(add).unwrap();
                self.panel.choose(Some(id));
            }
            self.show();
            self
        }

        fn with_effect(mut self, kind: &str) -> Self {
            let effect = Box::new(Effect::new(kind));
            let add =
                Command::AddEffect(Chain::Track(TrackId::new(0)), DeviceId::new(99), 0, effect);
            self.song.apply(add).unwrap();
            self.panel.choose(Some(DeviceId::new(99)));
            self.show();
            self
        }

        /// Adds an equaliser with this many points, and the longest words.
        fn with_equaliser(mut self, points: usize) -> Self {
            use fq_devices::equaliser::{ID, frequency, gain, on, shape};
            let id = DeviceId::new(98);
            let effect = Box::new(Effect::new(ID));
            let add = Command::AddEffect(Chain::Track(TrackId::new(0)), id, 0, effect);
            self.song.apply(add).unwrap();
            for place in 0..points {
                for (control, value) in [
                    (on(place), 1.0),
                    // A high shelf.
                    (shape(place), 2.0),
                    (frequency(place), 12_500.0),
                    (gain(place), -17.5),
                ] {
                    let set = Command::SetControl(id, ControlId(control.0), Some(value));
                    self.song.apply(set).unwrap();
                }
            }
            self.panel.choose(Some(id));
            self.show();
            self
        }

        fn tab(&mut self) -> WidgetId {
            let mut services = Services {
                text: &mut self.text,
                clipboard: &mut NoClipboard,
            };
            let tab = Event::KeyDown {
                key: Key::Tab,
                modifiers: Modifiers::default(),
                repeat: false,
            };
            self.tree.event(&tab, &mut services);
            self.tree.focused().unwrap()
        }

        /// Every widget in a card that is shown.
        fn inside(&self, card: WidgetId) -> Vec<WidgetId> {
            let Card { header, body, .. } = card_of(&self.tree, card);
            let mut ids: Vec<_> = header.switch.into_iter().chain(header.name).collect();
            ids.extend(header.sounds.into_iter().flatten());
            let right = header.list.iter().chain(&header.words);
            ids.extend(right.chain(&header.menu));
            let cell = |cell: &Cell| match *cell {
                Cell::Main(id) | Cell::Dial(id) | Cell::Wide(id) => vec![id],
                Cell::Menu { name, id } => vec![name, id],
                Cell::Pair(both) => both.into_iter().flatten().collect(),
            };
            match body {
                Body::Empty => {}
                Body::Message(id) => ids.push(*id),
                Body::Panel(panel) => {
                    ids.extend(panel.tabs);
                    ids.push(panel.sentence);
                    ids.extend(panel.side);
                    ids.push(panel.picture);
                    ids.extend(panel.row);
                    ids.extend(&panel.dials);
                }
                Body::Compressor(parts) => {
                    ids.extend([parts.words, parts.picture, parts.listen, parts.matching]);
                    let cells = parts.cells.iter();
                    ids.extend(cells.flat_map(|(name, id)| name.iter().chain([id]).copied()));
                }
                Body::Limiter(parts) => {
                    ids.extend([parts.words, parts.picture]);
                    let cells = parts.cells.iter();
                    ids.extend(cells.flat_map(|(name, id)| name.iter().chain([id]).copied()));
                }
                Body::Soften(parts) => {
                    ids.extend([parts.words, parts.picture, parts.hear]);
                    ids.extend(&parts.dials);
                }
                Body::Core(core) => {
                    let is_low = self.tree.rect(core.waves[0].picture).h == 0.0;
                    let is_narrow = core.there[2..].contains(&true);
                    let waves = core.waves.iter().zip(core.there);
                    for (wave, _) in waves.filter(|(_, there)| *there) {
                        ids.push(wave.title);
                        ids.extend(wave.switch.into_iter().chain(wave.menu));
                        ids.extend(match (is_low, is_narrow) {
                            (true, _) => vec![wave.list],
                            (false, true) => vec![wave.picture, wave.shape, wave.list],
                            (false, false) => vec![wave.picture, wave.row],
                        });
                        ids.extend(wave.dials);
                    }
                    ids.extend((!is_low).then_some(core.title));
                    ids.push(core.picture);
                    ids.extend(core.dials.into_iter().chain(core.pressure));
                }
                Body::Controls {
                    pictures,
                    cells,
                    blocks,
                    more,
                } => {
                    // A low card with many controls in a narrow panel has no picture.
                    let shows = |id: &&WidgetId| self.tree.rect(**id).w > 0.0;
                    ids.extend(pictures.iter().filter(shows));
                    ids.extend(cells.iter().flat_map(cell));
                    for block in blocks.iter().filter(|_| *more) {
                        ids.push(block.name);
                        ids.extend(block.cells.iter().flat_map(cell));
                    }
                }
                Body::Drums(drums) => {
                    ids.extend(&drums.pads);
                    // A low card in a narrow panel has no picture.
                    ids.extend(Some(drums.picture).filter(|id| self.tree.rect(*id).w > 0.0));
                    ids.extend([drums.names[drums.chosen], drums.hear]);
                    ids.extend(drums.cells[drums.chosen].iter().flat_map(cell));
                }
            }
            ids
        }
    }

    fn card_of(tree: &Tree, id: WidgetId) -> &Card {
        tree.get::<Card>(id).unwrap()
    }

    /// Gives the panel the whole window.
    struct Frame;

    impl Widget for Frame {
        fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
            for child in ctx.children() {
                ctx.layout_child(child, max);
                ctx.place_child(child, 0.0, 0.0);
            }
            max
        }

        fn access(&self, node: &mut accesskit::Node) {
            node.set_role(accesskit::Role::GenericContainer);
        }
    }

    #[test]
    fn every_control_has_one_widget_and_changes_one_value() {
        let mut test = Test::new(LARGE);
        let device = Synth::new().descriptor();
        let core = test.panel.now().card;
        // The card stands for those without a dial or a list. All of them change in another
        // way, apart from "One note at a time", which Slide turns on, the panels' own choices,
        // and two old dials that the others took over from.
        let (others, own): (Vec<_>, Vec<_>) = test
            .panel
            .now()
            .shown
            .controls
            .iter()
            .map(|c| (c.parameter.id, c.id))
            .partition(|(_, id)| *id == core);
        let mut all: Vec<_> = others.iter().chain(&own).map(|(id, _)| id.0).collect();
        all.sort_unstable();
        let mut expected: Vec<_> = device.parameters.iter().map(|p| p.id.0).collect();
        expected.sort_unstable();
        assert_eq!(all, expected);
        let others: BTreeSet<_> = others.iter().map(|(id, _)| id.0).collect();
        let expected = [
            BRIGHTNESS,
            MOVEMENT,
            ONE_NOTE,
            WAVE_2_ON,
            // The points of a picture.
            VOLUME_ATTACK,
            VOLUME_DECAY,
            VOLUME_SUSTAIN,
            VOLUME_RELEASE,
            FILTER_ATTACK,
            FILTER_DECAY,
            FILTER_SUSTAIN,
            FILTER_RELEASE,
            // Buttons with a picture of it.
            SWEEP_WAVE,
            MOVEMENT_PANEL,
            FILTER_PANEL,
            SPREAD_PANEL,
            SLIDE_PANEL,
            // Buttons in the top line.
            FILTER_WAVES,
            MOVEMENT_WAVES,
            // "+ Add wave", and the dot and the menu of each.
            WAVE_3_STATE,
            WAVE_4_STATE,
        ];
        assert_eq!(others, expected.iter().map(|id| id.0).collect());
        let own: BTreeSet<_> = own.iter().map(|(id, _)| id.0).collect();
        // Until it has a speed of its own, the sweep goes as fast as Movement.
        let set_up: &[(ParameterId, f32)] = &[(SWEEP_WAVE, 1.0)];
        for parameter in device.parameters.iter().filter(|p| own.contains(&p.id.0)) {
            for (id, value) in set_up.iter().filter(|_| parameter.id == SWEEP_SPEED) {
                test.set(id.0, *value);
                test.show();
            }
            let id = test.control(parameter.id);
            let (action, value) = match &parameter.kind {
                ParameterKind::Number {
                    max, min, default, ..
                } => {
                    let value = if default == max { *min } else { *max };
                    (Action::ValueChanged(value.into()), value)
                }
                _ => {
                    let other = 1 - (parameter.default_value() as usize).min(1);
                    (Action::Chosen(other), other as f32)
                }
            };
            let edits = test.act(id, action);
            assert_eq!(edits, [control(parameter.id, Some(value))]);
            assert!(test.says_changed(), "{}", parameter.name);
            let shows = |test: &Test| match (test.tree.get::<Dial>(id), test.tree.get::<Slider>(id))
            {
                (Some(dial), _) => dial.value() as f32,
                (_, Some(slider)) => slider.value() as f32,
                _ => {
                    let menu = test.tree.get::<MenuButton>(id).unwrap();
                    menu.chosen().unwrap() as f32
                }
            };
            assert_eq!(shows(&test), value);
            // As undo does.
            test.song = Song::default();
            assert!(test.show());
            assert_eq!(shows(&test), parameter.default_value());
            assert!(!test.says_changed());
            assert!(!test.show(), "nothing is left to change");
        }
    }

    #[test]
    fn the_default_is_always_stored_as_nothing() {
        let mut test = Test::new(LARGE);
        let cutoff = test.control(CUTOFF);
        test.act(cutoff, Action::ValueChanged(800.0));
        let edits = test.act(cutoff, Action::ValueChanged(2_500.0));
        assert_eq!(edits, [control(CUTOFF, None)]);
        let wave = test.control(WAVE_1);
        let edits = test.act(wave, Action::Chosen(2));
        assert_eq!(edits, [control(WAVE_1, None)]);
        test.choose_preset(0);
        assert_eq!(test.song, Song::default());
    }

    #[test]
    fn a_preset_replaces_the_whole_sound() {
        let mut test = Test::new(LARGE);
        for (place, preset) in PRESETS.iter().enumerate() {
            for (id, value) in [(SOFTNESS, 30.0), (GLIDE, 500.0), (CUTOFF, 90.0)] {
                test.act(test.control(id), Action::ValueChanged(value));
            }
            assert!(test.says_changed());
            let edits = test.choose_preset(place);
            let first_set = edits
                .iter()
                .position(|e| matches!(e, Command::SetControl(.., Some(_))));
            let last_clear = edits
                .iter()
                .rposition(|e| matches!(e, Command::SetControl(.., None)));
            assert!(first_set.is_none_or(|set| set > last_clear.unwrap()));
            let expected: BTreeMap<_, _> = preset.values.iter().map(|(id, v)| (id.0, *v)).collect();
            let sound = instrument(&test.song, TrackId::new(0)).1;
            let values = sound.controls().map(|(id, value)| (id.0, value));
            assert_eq!(
                values.collect::<BTreeMap<_, _>>(),
                expected,
                "{}",
                preset.name
            );
            assert!(!test.says_changed(), "{}", preset.name);
            let list = test.tree.get::<MenuButton>(test.panel.presets()).unwrap();
            assert_eq!(
                list.chosen().map(|item| test.panel.now().order[item]),
                Some(place)
            );
        }
    }

    #[test]
    fn the_first_preset_has_two_names_that_mean_the_same() {
        let mut test = Test::new(LARGE);
        test.name(PresetId(PRESETS[0].id.0));
        assert!(!test.show());
        test.name(PresetId(u32::MAX));
        assert!(test.show());
        let list = test.tree.get::<MenuButton>(test.panel.presets()).unwrap();
        assert_eq!(list.chosen(), None, "it says that the sound is unknown");
        assert!(!test.says_changed());
    }

    #[test]
    fn values_the_synth_does_not_allow_are_shown_as_it_plays_them() {
        let mut test = Test::new(LARGE);
        for (id, value) in [(CUTOFF.0, 1e9), (WAVE_1.0, 99.0), (999, 1.0)] {
            test.set(id, value);
        }
        test.show();
        assert_eq!(test.dial(CUTOFF), 20_000.0);
        let menu = test.tree.get::<MenuButton>(test.control(WAVE_1)).unwrap();
        assert_eq!(menu.chosen(), Some(3));
    }

    #[test]
    fn a_track_says_what_it_plays() {
        let name = |test: &Test| sound_name(test.song.tracks().next().unwrap().1);
        let mut test = Test::new(LARGE);
        assert_eq!(name(&test), PRESETS[0].name, "a new song");
        test.choose_preset(2);
        assert_eq!(name(&test), PRESETS[2].name);
        test.set(SOFTNESS.0, 0.123);
        assert!(test.show() && test.says_changed());
        assert_eq!(name(&test), PRESETS[2].name, "a changed one keeps its name");
        test.name(PresetId(9_999));
        assert_eq!(name(&test), "Unknown sound");

        let mut drums = Test::with(LARGE, drum_kit::ID);
        assert_eq!(name(&drums), "Plain Oak", "a new drum track");
        drums.choose_preset(1);
        assert_eq!(name(&drums), "Quick Step");
        drums.name(PresetId(PRESETS[2].id.0));
        assert_eq!(
            name(&drums),
            "Unknown sound",
            "a number from the synth's list"
        );
        drums.name(PresetId(9_999));
        assert_eq!(name(&drums), "Unknown sound", "a number from no list");
        let unknown = Test::with(LARGE, "org.example.other");
        assert_eq!(name(&unknown), "Unknown instrument");
    }

    #[test]
    fn presets_are_listed_by_category() {
        let order = preset_order(PRESETS);
        let categories: Vec<_> = order.iter().map(|i| PRESETS[*i].category).collect();
        assert!(categories.is_sorted());
        assert_eq!(order.len(), PRESETS.len());
        let items = preset_items(PRESETS, &order);
        assert_eq!(items[0], MenuItem::new("Bass: Deep Water"));
        let keys = MenuItem::new("Keys: Clear Morning").line_above();
        assert!(items.contains(&keys));
    }

    #[test]
    fn tab_visits_everything_shown_in_order() {
        let pages = [
            (LARGE, 0, 0),
            (LARGE, 1, 1),
            (LARGE, 2, 2),
            (SMALL, 0, 0),
            (SMALL, 0, 2),
        ];
        for ((size, page, waves), points) in pages.iter().flat_map(|p| [0, 8].map(|n| (*p, n))) {
            let mut test = Test::new(size).with_panels().with_echoes(2);
            test = test.with_equaliser(points);
            for _ in 0..waves {
                test.ask(Request::AddWave);
            }
            test.show_tab(page);
            let mut order = Vec::new();
            if size == LARGE {
                let map = test.tree.get::<RouteMap>(test.panel.map()).unwrap();
                order.extend(map.shown());
                order.push(test.panel.add_panel()[0]);
            }
            let waves = test.panel.synth().core.waves.clone();
            let drawings = waves.map(|wave| wave.shape);
            for card in test.panel.cards_shown() {
                let widgets = test.inside(card);
                // Words cannot have the keyboard. A picture gives it to its points, and the
                // row of a filter's types to its icons.
                for id in widgets {
                    let children = test.tree.children(id);
                    if let Some(graph) = test.tree.get::<Graph>(id) {
                        let points = children.iter().enumerate();
                        order.extend(points.filter(|(i, _)| graph.is_there(*i)).map(|(_, id)| id));
                    } else if !children.is_empty() {
                        order.extend(children);
                    } else if test.tree.get::<Label>(id).is_none()
                        && !drawings.contains(&id)
                        && test.tree.get::<crate::filter_panel::Sentence>(id).is_none()
                    {
                        order.push(id);
                    }
                }
            }
            if size == SMALL {
                order.push(test.panel.add_panel()[1]);
            }
            let visited: Vec<_> = order.iter().map(|_| test.tab()).collect();
            let first = order.iter().position(|id| *id == visited[0]).unwrap();
            let around = order[first..].iter().chain(&order[..first]);
            // The instrument's list is between its two arrows on the screen as well.
            assert_eq!(visited, around.copied().collect::<Vec<_>>(), "{page}");
        }
    }

    #[test]
    fn nothing_overlaps_sticks_out_or_is_cut() {
        let short = Size::new(400.0, 150.0);
        for size in [SMALL, LARGE, Size::new(400.0, 900.0), short] {
            for kind in [Track::SYNTH, drum_kit::ID, "org.example.other"] {
                // How many effects, which tab of the synth's filter and how many more waves.
                for (count, page, waves) in [
                    (0, None, 0),
                    (2, Some(0), 1),
                    (2, Some(1), 0),
                    (8, Some(2), 2),
                    (1, None, 0),
                    (3, None, 0),
                    (4, None, 0),
                    (5, None, 0),
                    (9, None, 0),
                ] {
                    // One is a compressor, 3 and 4 an equaliser, without points and full, 5 Soften S and 9 a limiter.
                    let mut test = Test::with(size, kind);
                    test = match count {
                        1 => test.with_effect(compressor::ID),
                        3 => test.with_equaliser(0),
                        4 => test.with_equaliser(8),
                        5 => test.with_effect(soften_s::ID),
                        9 => test.with_effect(limiter::ID),
                        _ => test.with_echoes(count),
                    };
                    let what = format!("{count} on {kind} in {size:?}, {page:?}, {waves}");
                    if kind == drum_kit::ID {
                        // "Put back" shows.
                        test.act(test.control(ParameterId(11)), Action::ValueChanged(3.0));
                    }
                    if kind == Track::SYNTH {
                        test.act(test.control(SOFTNESS), Action::ValueChanged(30.0));
                        for _ in 0..waves {
                            test.ask(Request::AddWave);
                        }
                        if let Some(page) = page {
                            test = test.with_panels();
                            test.show_tab(page);
                        }
                    }
                    let mut end = 0.0;
                    for card in test.panel.cards_shown() {
                        let whole = test.tree.rect(card);
                        assert!(whole.x > end || end == 0.0, "{what}");
                        end = whole.x + whole.w;
                        let ids = test.inside(card);
                        let areas: Vec<_> = ids.iter().map(|id| test.tree.rect(*id)).collect();
                        for (i, area) in areas.iter().enumerate() {
                            assert!(area.w > 0.0 && area.h > 0.0, "{what}");
                            assert!(area.x >= whole.x && area.y >= whole.y, "{what}");
                            assert!(area.x + area.w <= whole.x + whole.w + 0.01, "{what}");
                            assert!(area.y + area.h <= whole.y + whole.h + 0.01, "{what}");
                            for other in &areas[..i] {
                                let both = area.intersect(*other);
                                let apart = both.w <= 0.01 || both.h <= 0.01;
                                assert!(apart, "{area:?} and {other:?} overlap, {what}");
                            }
                        }
                        for line in &card_of(&test.tree, card).lines {
                            assert_eq!(line.w.min(line.h), 1.0);
                            let line =
                                Rect::new(whole.x + line.x, whole.y + line.y, line.w, line.h);
                            for area in &areas {
                                let both = line.intersect(*area);
                                assert!(both.is_empty(), "{line:?} is on {area:?}, {what}");
                            }
                        }
                    }
                    // The synth hides the pictures of panels that are not in front.
                    if size == LARGE && kind != Track::SYNTH {
                        for picture in test.panel.pictures() {
                            assert!(test.tree.rect(picture).w > 0.0, "{what}");
                        }
                    }
                    let add = if kind != Track::SYNTH {
                        test.panel.add()[usize::from(count == 8)]
                    } else if size.h < route_map::LEAST_ROOM {
                        test.panel.add_panel()[1]
                    } else {
                        continue;
                    };
                    assert!(test.tree.rect(add).x > end, "{what}");
                }
            }
        }
    }

    #[test]
    fn no_word_is_cut() {
        for size in [SMALL, LARGE] {
            let kinds = [Track::SYNTH, drum_kit::ID, "org.example.other"];
            for (kind, effects) in kinds
                .iter()
                .flat_map(|k| [0, 2, 8, 1, 3, 4, 5, 6, 7].map(|e| (*k, e)))
            {
                let mut test = Test::with(Size::new(16_000.0, size.h), kind);
                // 3 is a compressor, 4 and 5 are an equaliser, without points and full, and 6
                // is Soften S. 7 is a limiter.
                test = match effects {
                    3 => test.with_effect(compressor::ID),
                    4 => test.with_equaliser(0),
                    5 => test.with_equaliser(8),
                    6 => test.with_effect(soften_s::ID),
                    7 => test.with_effect(limiter::ID),
                    _ => test.with_echoes(effects),
                };
                if kind == Track::SYNTH {
                    test.act(test.control(SOFTNESS), Action::ValueChanged(30.0));
                    // The longest names and values.
                    for _ in 0..effects.min(2) {
                        test.ask(Request::AddWave);
                    }
                    for [wave, tuning, fine, level] in synth_panels::WAVE_CONTROLS {
                        test.set(wave.0, 1.0);
                        test.set(level.0, -59.9);
                        test.set(tuning.0, -24.0);
                        test.set(fine.0, -100.0);
                    }
                    test.show();
                    if effects > 0 {
                        test = test.with_panels();
                        test.show_tab(effects as usize % 3);
                    }
                }
                let mut scene = Scene::default();
                test.tree.paint(&mut scene);
                let mut count = 0;
                for (item, clip) in scene.items() {
                    if let Primitive::Text { layout, origin, .. } = item {
                        let [x, y] = *origin;
                        let word = Rect::new(x, y, layout.width(), layout.height());
                        let seen = word.intersect(clip);
                        assert!(seen.w >= word.w - 0.01, "{word:?} is cut by {clip:?}");
                        count += 1;
                    }
                }
                // From 3 to 7, it is one effect, and Soften S has fewer words.
                let fewest = match effects {
                    3..6 | 7 => 10,
                    6 => 7,
                    _ => 10 * effects,
                };
                assert!(count > 2 + fewest);
            }
        }
    }

    #[test]
    fn the_instrument_fits_the_smallest_window() {
        for kind in [Track::SYNTH, drum_kit::ID] {
            let mut test = Test::with(SMALL, kind);
            if kind == Track::SYNTH {
                test.act(test.control(SOFTNESS), Action::ValueChanged(30.0));
            }
            let card = test.tree.rect(test.panel.cards()[0]);
            assert!(card.x + card.w <= SMALL.w, "{kind}: {card:?}");
            assert!(card.y + card.h <= SMALL.h, "{kind}: {card:?}");
        }
    }

    #[test]
    fn a_kit_and_one_effect_fit_a_large_window() {
        let test = Test::with(LARGE, drum_kit::ID).with_echoes(1);
        let add = test.tree.rect(test.panel.add()[0]);
        assert!(add.x + add.w <= LARGE.w, "{add:?}");
    }

    #[test]
    fn every_part_of_a_kit_is_in_one_drum() {
        let mut test = Test::with(LARGE, drum_kit::ID);
        let kit = drum_kit::DrumKit::new().descriptor();
        assert_eq!(test.panel.now().shown.controls.len(), kit.parameters.len());
        for (i, place) in PLACES.iter().enumerate() {
            let pad = test.panel.pads()[i];
            assert_eq!(test.panel.heard(pad, &Action::Pressed), Some(place.pitch));
            assert_eq!(test.panel.heard(pad, &Action::Lifted(1.0)), None);
            assert_eq!(test.show(), i > 0);
            let chosen = test.panel.pads().iter();
            let chosen = chosen.map(|pad| test.tree.get::<Pad>(*pad).unwrap().is_chosen());
            assert_eq!(
                chosen.collect::<Vec<_>>(),
                [0, 1, 2, 3, 4, 5].map(|p| p == i)
            );
            let hear = test.panel.hear();
            assert_eq!(test.panel.heard(hear, &Action::Pressed), Some(place.pitch));
            let inside = test.inside(test.panel.cards()[0]);
            let own = kit.parameters.iter().filter(|p| {
                let drum = drum_kit::place_of(p.id);
                drum.is_some_and(|drum| drum.pitch == place.pitch)
            });
            let own: Vec<_> = own.map(|p| test.control(p.id)).collect();
            assert_eq!(own.len(), 7);
            assert!(own.iter().all(|id| inside.contains(id)));
        }
        assert!(test.panel.has_preset(KITS[0].id));
    }

    #[test]
    fn a_kit_is_chosen_like_a_sound_of_the_synth() {
        let mut test = Test::with(LARGE, drum_kit::ID);
        let list = |test: &Test| {
            let list = test.tree.get::<MenuButton>(test.panel.presets()).unwrap();
            list.chosen()
        };
        assert_eq!(list(&test), Some(0), "Plain Oak");
        let [before, after] = test.panel.steps();
        test.act(before, Action::Pressed);
        assert_eq!(list(&test), Some(KITS.len() - 1), "past the start");
        test.act(after, Action::Pressed);
        assert_eq!(list(&test), Some(0), "past the end");
        assert!(
            test.song
                .tracks()
                .next()
                .unwrap()
                .1
                .instrument()
                .1
                .controls()
                .next()
                .is_none()
        );

        for (place, kit) in KITS.iter().enumerate() {
            test.choose_preset(place);
            let sound = instrument(&test.song, TrackId::new(0)).1;
            let values: BTreeMap<_, _> = sound.controls().map(|(id, v)| (id.0, v)).collect();
            let expected: BTreeMap<_, _> = kit.values.iter().map(|(id, v)| (id.0, *v)).collect();
            assert_eq!(values, expected, "{}", kit.name);
            assert!(!test.says_changed(), "{}", kit.name);
        }

        // "Changed" and "Put back".
        test.choose_preset(3);
        let start = test.song.clone();
        test.act(test.control(ParameterId(11)), Action::ValueChanged(7.0));
        assert!(test.says_changed());
        test.act(test.panel.put_back(), Action::Pressed);
        assert_eq!(test.song, start);
        assert!(!test.says_changed());
    }

    #[test]
    fn a_kit_from_before_there_were_kits_is_plain_oak_or_changed() {
        let mut test = Test::with(LARGE, drum_kit::ID);
        assert!(!test.says_changed());
        test.set(12, 200.0);
        test.show();
        assert!(test.says_changed());
        let list = test.tree.get::<MenuButton>(test.panel.presets()).unwrap();
        assert_eq!(list.chosen(), Some(0));
    }

    #[test]
    fn a_kit_shows_every_control_and_a_picture_if_there_is_room() {
        let low = Size::new(LARGE.w, SMALL.h);
        for (size, has_picture) in [(SMALL, false), (low, true), (LARGE, true)] {
            let test = Test::with(size, drum_kit::ID);
            let card = test.panel.cards()[0];
            let Body::Drums(drums) = &card_of(&test.tree, card).body else {
                panic!("a kit has pads");
            };
            assert_eq!(test.tree.rect(drums.picture).w > 0.0, has_picture);
            assert_eq!(drums.cells[0].len(), 7);
            let area = test.tree.rect(card);
            assert!(area.x + area.w <= size.w, "{area:?}");
            for cell in &drums.cells[0] {
                let (Cell::Main(id) | Cell::Dial(id) | Cell::Wide(id)) = *cell else {
                    panic!("a drum has only dials");
                };
                let dial = test.tree.rect(id);
                assert!(dial.w >= 82.0 && dial.h >= crate::control::CELL, "{dial:?}");
                assert_eq!(area.intersect(dial), dial);
            }
        }
    }

    #[test]
    fn an_effect_keeps_its_card() {
        let mut test = Test::new(LARGE).with_echoes(3);
        let cards = test.panel.cards();
        let id = |place: u64| DeviceId::new(100 + place);
        let first = test.song.effect(id(0)).unwrap().clone();
        test.song.apply(Command::MoveEffect(id(2), 0)).unwrap();
        assert!(test.show());
        assert_eq!(test.panel.cards(), [cards[0], cards[3], cards[1], cards[2]]);
        // One that comes back uses a card that is free, and no other card changes.
        test.song.apply(Command::RemoveEffect(id(0))).unwrap();
        test.show();
        assert_eq!(test.panel.cards(), [cards[0], cards[3], cards[2]]);
        let back = Command::AddEffect(Chain::Track(TrackId::new(0)), id(0), 2, Box::new(first));
        test.song.apply(back).unwrap();
        test.show();
        assert_eq!(test.panel.cards(), [cards[0], cards[3], cards[2], cards[1]]);
        assert_eq!(test.panel.effects.len(), 3);
        assert!(!test.show(), "nothing is left to change");
    }

    #[test]
    fn a_point_goes_back_to_the_sound_that_was_chosen() {
        let mut test = Test::new(LARGE);
        for (place, preset) in PRESETS.iter().enumerate() {
            test.choose_preset(place);
            let start = test.song.clone();
            for (picture, points) in test.panel.pictures().into_iter().zip([1, 3]) {
                for point in 0..points {
                    test.act(picture, Action::PointMoved(point, [0.31, 0.77]));
                    test.act(picture, Action::PointReset(point));
                    assert_eq!(test.song, start, "{point} in {}", preset.name);
                }
            }
        }
    }

    /// What can be seen of the synth, in every tab of its filter.
    fn look(test: &mut Test) -> Vec<String> {
        let mut seen = Vec::new();
        for page in 0..3 {
            test.show_tab(page);
            let cards = test.panel.cards_shown();
            seen.push(format!("{} cards", cards.len()));
            for id in cards.into_iter().flat_map(|card| test.inside(card)) {
                let tree = &test.tree;
                let types = tree.children(id).iter();
                let types = types.filter_map(|id| tree.get::<TypeButton>(*id));
                seen.extend(types.map(|kind| format!("{}", kind.is_chosen())));
                if let Some(dial) = tree.get::<Dial>(id) {
                    seen.push(format!("{:?}", dial.value()));
                } else if let Some(slider) = tree.get::<Slider>(id) {
                    seen.push(format!("{:?}", slider.value()));
                } else if let Some(menu) = tree.get::<MenuButton>(id) {
                    seen.push(format!("{:?}", menu.chosen()));
                } else if let Some(graph) = tree.get::<Graph>(id) {
                    seen.push(format!("{:?}", graph.points()));
                } else if let Some(button) = tree.get::<WaveButton>(id) {
                    seen.push(format!("{}", button.chosen));
                } else if let Some(switch) = tree.get::<Switch>(id) {
                    seen.push(format!("{}", switch.on));
                }
            }
        }
        seen
    }

    #[test]
    fn whatever_differs_from_its_default_can_be_seen() {
        for size in [SMALL, LARGE] {
            let usual = look(&mut Test::new(size));
            for parameter in &Synth::new().descriptor().parameters {
                let values = match &parameter.kind {
                    ParameterKind::Number { min, max, .. } => vec![*min, *max],
                    ParameterKind::Choice { names, .. } => {
                        (0..names.len()).map(|item| item as f32).collect()
                    }
                    _ => vec![0.0, 1.0],
                };
                let default = parameter.default_value();
                for value in values.into_iter().filter(|value| *value != default) {
                    if Panel::ALL
                        .iter()
                        .any(|panel| panel.choice() == parameter.id)
                        && (value == PANEL_ON) == (parameter.id == FILTER_PANEL)
                    {
                        // The filter shows and is on by default, and the others are not there.
                        continue;
                    }
                    // There is no movement to take away, and the sweep is a sine already, as
                    // Movement is.
                    let is_same = [(MOVEMENT, -100.0), (SWEEP_WAVE, 1.0)];
                    if is_same.contains(&(parameter.id, value)) {
                        continue;
                    }
                    let mut test = Test::new(size);
                    test.set(parameter.id.0, value);
                    if parameter.id == SWEEP_SPEED {
                        // It is only used with a wave of its own.
                        test.set(SWEEP_WAVE.0, 1.0);
                    }
                    let wave = [(WAVE_3, WAVE_3_STATE), (WAVE_4, WAVE_4_STATE)];
                    let wave = wave
                        .iter()
                        .find(|(first, state)| (first.0..state.0).contains(&parameter.id.0));
                    if let Some((_, state)) = wave {
                        // Its controls are not there without the wave.
                        test.set(state.0, WAVE_ON);
                        test.show();
                        let other = look(&mut test);
                        test.set(parameter.id.0, default);
                        test.show();
                        assert_ne!(look(&mut test), other, "{}", parameter.name);
                        continue;
                    }
                    if [FILTER_WAVES, MOVEMENT_WAVES].contains(&parameter.id) && value > 2.0 {
                        // Any choice of Waves 1 and 2, with one of the others.
                        test.set(WAVE_3_STATE.0, WAVE_ON);
                        test.set(WAVE_4_STATE.0, WAVE_ON);
                        let is_every = value == 15.0;
                        test.set(VIBRATO.0, 20.0);
                        test.show();
                        let other = look(&mut test);
                        test.set(parameter.id.0, default);
                        test.show();
                        assert_eq!(look(&mut test) == other, is_every, "{value}");
                        continue;
                    }
                    if parameter.id == MOVEMENT_WAVES {
                        // Its buttons are on a panel that is not there without this.
                        test.set(VIBRATO.0, 20.0);
                        test.show();
                        let other = look(&mut test);
                        test.set(MOVEMENT_WAVES.0, default);
                        test.show();
                        assert_ne!(look(&mut test), other);
                        continue;
                    }
                    test.show();
                    let name = &parameter.name;
                    assert_ne!(look(&mut test), usual, "{name} at {value} in {size:?}");
                }
            }
        }
    }

    #[test]
    fn the_map_has_a_name_for_everything_there_is_room_for() {
        let words = |test: &Test| -> Vec<(String, bool)> {
            let map = test.tree.get::<RouteMap>(test.panel.map()).unwrap();
            let names = map.shown().into_iter();
            let names = names.map(|id| test.tree.get::<Name>(id).unwrap());
            names.map(|name| (name.text.clone(), name.on)).collect()
        };
        let mut test = Test::new(LARGE);
        let on = |name: &str| (name.to_owned(), true);
        assert_eq!(words(&test), ["Wave 1", "Wave 2", "Filter"].map(on));
        let mut test = {
            test.ask(Request::SwitchPanel(Panel::Filter));
            test.set(WAVE_2_ON.0, 0.0);
            test.with_panels().with_echoes(2)
        };
        let names = [
            "Wave 1", "Wave 2", "Movement", "Filter", "Spread", "Slide", "Echo", "Echo 2",
        ];
        let expected = names.map(|name| (name.to_owned(), !["Wave 2", "Filter"].contains(&name)));
        assert_eq!(words(&test), expected);
        let order = names.map(|name| {
            let place = words(&test).iter().position(|(other, _)| other == name);
            let map = test.tree.get::<RouteMap>(test.panel.map()).unwrap();
            test.tree.rect(map.shown()[place.unwrap()]).x
        });
        assert!(order[2..].is_sorted());
        let leaves_some_out = |test: &Test| {
            let map = test.tree.get::<RouteMap>(test.panel.map()).unwrap();
            map.leaves_some_out()
        };
        assert!(!leaves_some_out(&test));
        // A narrow panel ends with "…", and nothing is on top of the button.
        test.size = Size::new(640.0, 512.0);
        test.show();
        assert!(leaves_some_out(&test));
        let shown = words(&test).len();
        assert!((4..names.len()).contains(&shown), "{shown}");
        let map = test.tree.get::<RouteMap>(test.panel.map()).unwrap();
        let last = test.tree.rect(*map.shown().last().unwrap());
        let add = test.tree.rect(test.panel.add_panel()[0]);
        assert!(last.x + last.w < add.x);
    }
    #[test]
    fn the_map_numbers_more_than_two_waves() {
        let mut test = Test::new(LARGE);
        test.ask(Request::AddWave);
        test.ask(Request::AddWave);
        test.ask(Request::RemoveWave(2));
        test.ask(Request::SwitchWave(1));
        let buttons = test.panel.synth().panel(Panel::Filter).waves.unwrap().more;
        let after = |test: &Test| {
            let map = test.tree.get::<RouteMap>(test.panel.map()).unwrap();
            let shown = map.shown();
            let filter = test.tree.get::<Name>(shown[3]).unwrap();
            assert_eq!(filter.text, "Filter");
            (shown, filter.after().to_owned())
        };
        let (shown, words) = after(&test);
        assert_eq!((shown.len(), words.as_str()), (4, ""));
        let map = test.tree.get::<RouteMap>(test.panel.map()).unwrap();
        let places = [0, 1, 2].map(|i| map.place_of(shown[i]).unwrap());
        assert_eq!(places, [0, 1, 3].map(Place::Wave));
        let xs: Vec<_> = shown.iter().map(|id| test.tree.rect(*id).x).collect();
        assert!(xs.is_sorted(), "{xs:?}");
        let before = test.tree.rect(shown[3]).w;
        test.act(buttons[2], Action::Pressed);
        test.act(buttons[4], Action::Pressed);
        let (shown, words) = after(&test);
        assert_eq!(words, "2 4");
        assert!(test.tree.rect(shown[3]).w > before);
    }
}
