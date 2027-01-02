//! The Mixer tab: a strip for each track, and one for the whole song.
//!
//! Like the list of tracks, it never changes the song. It shows what the studio tells it to,
//! and turns what people do into [`Request`]s.

use std::{collections::BTreeSet, time::Instant};

use fq_gfx::{Rect, Scene, TextLayout};
use fq_model::{DeviceId, Song, Track, TrackId, TrackInfo};
use fq_ui::{
    accesskit,
    button::Button,
    fader::{self, Fader},
    look,
    menu::{MenuButton, MenuItem},
    meter::{self, Levels, Meter},
    slider::Slider,
    tree::{
        Action, Event, EventCtx, Handled, Key, LayoutCtx, PaintCtx, PointerShape, Pointing, Size,
        Tree, Widget, WidgetId,
    },
    turn::Turn,
};

use crate::knobs::Target;
use crate::{
    control, effect_row,
    mixer_effects::{self as fx, Chosen, Fx, FxIds},
    shell::{MARGIN, Panel},
    song_area::draw_text,
    track_list::{mute_button, shorten},
};
use fq_engine::listen::Listening;

const STRIP: f32 = 84.0;
const BETWEEN: f32 = 4.0;
const PITCH: f32 = STRIP + BETWEEN;
const MAIN: f32 = 96.0;
/// Before Main.
const BEFORE_MAIN: f32 = 12.0;
const NAME: f32 = 24.0;
const PAN: f32 = 22.0;
const BUTTONS: f32 = 28.0;
const BUTTON: f32 = 32.0;
const VALUE: f32 = 18.0;
/// Where the volume and its meter begin.
const TOP: f32 = NAME + PAN + BUTTONS;
/// The value, and the peak below it, which only Main has.
const BOTTOM: f32 = 2.0 * VALUE;
/// Between a volume and its meter.
const APART: f32 = 4.0;
const PAIR: f32 = fader::WIDTH + APART + meter::WIDTH;
/// The edge in the track's colour.
const EDGE: f32 = 2.0;
const LINE: f32 = 1.0;
/// Pan moves in steps of this many hundredths.
const PAN_STEP: f64 = 1.0;
/// How many widgets each strip has.
const EACH: usize = 6 + fx::WIDGETS;
/// The Listen menu's choices, in its order, with what the button says.
const CHOICES: [(Listening, &str, &str); 6] = [
    (Listening::Normal, "Normal", "Listen"),
    (Listening::Phone, "Phone", "Phone"),
    (Listening::Laptop, "Laptop", "Laptop"),
    (Listening::SmallSpeaker, "Small speaker", "Speaker"),
    (Listening::Mono, "Mono", "Mono"),
    (Listening::Quiet, "Quiet", "Quiet"),
];

/// Where Dim stands in that menu, after the choices. The other solo is after it.
pub const DIM_ITEM: usize = CHOICES.len();
pub const SOLO_ITEM: usize = DIM_ITEM + 1;

/// How the song is listened to, which is no part of it. The app opens with all of it off.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Hearing {
    pub listening: Listening,
    /// Everything is turned down while someone talks.
    pub dim: bool,
    /// A solo turns the other tracks down instead of off.
    pub solo_quiet: bool,
}

impl Hearing {
    /// The choice at this place of the menu.
    pub fn choice(item: usize) -> Option<Listening> {
        CHOICES.get(item).map(|(choice, ..)| *choice)
    }

    /// What is on, to say below the window, if anything is.
    pub fn says(&self) -> Option<&'static str> {
        use Listening::{Laptop, Mono, Normal, Phone, Quiet, SmallSpeaker};
        Some(match (self.listening, self.dim) {
            (Normal, false) => return None,
            (Normal, true) => "Dim is on, so everything is turned down. Exports are not changed.",
            (Phone, false) => "Listening as on a phone. Exports are not changed.",
            (Phone, true) => "Listening as on a phone, with Dim on. Exports are not changed.",
            (Laptop, false) => "Listening as on a laptop. Exports are not changed.",
            (Laptop, true) => "Listening as on a laptop, with Dim on. Exports are not changed.",
            (SmallSpeaker, false) => "Listening as on a small speaker. Exports are not changed.",
            (SmallSpeaker, true) => {
                "Listening as on a small speaker, with Dim on. Exports are not changed."
            }
            (Mono, false) => "Listening in mono. Exports are not changed.",
            (Mono, true) => "Listening in mono, with Dim on. Exports are not changed.",
            (Quiet, false) => "Listening quietly. Exports are not changed.",
            (Quiet, true) => "Listening quietly, with Dim on. Exports are not changed.",
        })
    }
}

fn listen_items(hearing: Hearing) -> Vec<MenuItem> {
    let choices = CHOICES
        .iter()
        .map(|(choice, name, _)| MenuItem::new(*name).ticked(*choice == hearing.listening));
    choices
        .chain([
            MenuItem::new("Dim").line_above().ticked(hearing.dim),
            MenuItem::new("Solo turns the others down")
                .line_above()
                .ticked(hearing.solo_quiet),
        ])
        .collect()
}

fn listen_button() -> MenuButton {
    MenuButton::new("Listen", listen_items(Hearing::default()))
        .width(MAIN - 16.0)
        .about("Hear the song as on a phone, in mono or quietly. It is never part of an export.")
}

/// The least height of a volume for the effects to have lines of their own.
const LEAST_FADER: f32 = 140.0;

/// How the strips share a height. In a low one the effects fold into one line, which takes
/// the place of the line below the value, so that a volume is as high as it would be
/// without them.
#[derive(Clone, Copy)]
struct Rows {
    /// Whether each effect has a line of its own.
    listed: bool,
    /// Where the pan begins.
    pan: f32,
    /// Where the volume begins.
    top: f32,
    /// What is below the volume.
    bottom: f32,
}

impl Rows {
    fn of(height: f32) -> Self {
        let listed = height - TOP - BOTTOM - fx::HEIGHT >= LEAST_FADER;
        let above = if listed { fx::HEIGHT } else { fx::ROW };
        Self {
            listed,
            pan: NAME + above,
            top: TOP + above,
            bottom: if listed { BOTTOM } else { VALUE },
        }
    }

    fn height(&self, of: f32) -> f32 {
        (of - self.top - self.bottom).max(0.0)
    }
}

/// What someone asked for. Tracks are given by their place.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Request {
    Choose(usize),
    /// Choose the track to the left or right.
    Step(isize),
    Mute(usize),
    Solo(usize),
    Volume(usize, f32),
    /// From -1 on the left to 1 on the right.
    Pan(usize, f32),
    MainVolume(f32),
    /// Show the effects on the whole song.
    ChooseMain,
    /// Let the sound pass those effects, or go through them again.
    CompareMain,
    /// An item of the Listen menu.
    Listen(usize),
    /// Forget the highest level of the song.
    ClearPeak,
    /// Remove the mark from the meter of a track.
    ClearMark(usize),
    ClearMainMark,
    /// Something about an effect of the track at this place.
    Effect(usize, Asked),
}

/// What someone asked of a strip's effects. Effects are given by their place on the track.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Asked {
    Open(usize),
    Switch(usize),
    Add(&'static str),
    Paste,
    /// Its name is being dragged.
    Lift(usize),
    /// It was let go, or put back if `false`.
    Drop(usize, bool),
    /// Move it by a key, sideways or up and down.
    Step(usize, [i8; 2]),
}

/// Whether a track is heard. A solo wins over mute.
pub fn is_heard(solo: &BTreeSet<TrackId>, id: TrackId, info: &TrackInfo) -> bool {
    if solo.is_empty() {
        !info.muted
    } else {
        solo.contains(&id)
    }
}

#[derive(Clone, Copy)]
pub struct StripIds {
    pub name: WidgetId,
    pub pan: WidgetId,
    pub mute: WidgetId,
    pub solo: WidgetId,
    pub fader: WidgetId,
    pub meter: WidgetId,
    pub effects: FxIds,
}

impl StripIds {
    fn all(&self) -> impl Iterator<Item = WidgetId> {
        let own = [
            self.name, self.pan, self.mute, self.solo, self.fader, self.meter,
        ];
        own.into_iter().chain(self.effects.all())
    }
}

#[derive(Clone, Copy)]
pub struct MainIds {
    pub name: WidgetId,
    pub compare: WidgetId,
    /// How the song is listened to.
    pub listen: WidgetId,
    pub fader: WidgetId,
    pub meter: WidgetId,
    pub peak: WidgetId,
}

/// The widgets. There are always enough strips for the most tracks, and those that are not
/// needed are hidden. A strip belongs to a place, not to a track.
pub struct Mixer {
    area: WidgetId,
    strips_area: WidgetId,
    strips: Vec<StripIds>,
    main: MainIds,
    /// The track in each strip.
    ids: Vec<TrackId>,
    chosen: usize,
    /// The highest level of the song since it started to play, where 1 is full.
    peak: f32,
    /// The effects of the track in each strip.
    effects: Vec<Vec<Fx>>,
}

impl Mixer {
    pub fn new(tree: &mut Tree, parent: WidgetId) -> Self {
        let area = tree.add(parent, Area::default());
        let strips_area = tree.add(area, Strips::default());
        let strips = (0..Song::MOST_TRACKS)
            .map(|_| {
                // In the order that Tab follows.
                let name = tree.add(strips_area, Name::default());
                let effects = FxIds::new(tree, strips_area);
                StripIds {
                    name,
                    effects,
                    pan: tree.add(strips_area, Pan::new()),
                    mute: tree.add(strips_area, mute_button(false).width(BUTTON)),
                    solo: tree.add(strips_area, solo_button(false)),
                    fader: tree.add(strips_area, Fader::new("Volume", 0.0)),
                    meter: tree.add(strips_area, Meter::default()),
                }
            })
            .collect();
        let main = MainIds {
            name: tree.add(area, main_button(false)),
            listen: tree.add(area, listen_button()),
            compare: tree.add(area, compare_button(true)),
            fader: tree.add(area, Fader::new("Main volume", 0.0)),
            peak: tree.add(area, Peak::default()),
            meter: tree.add(area, Meter::default()),
        };
        Self {
            area,
            strips_area,
            strips,
            main,
            ids: Vec::new(),
            chosen: 0,
            peak: 0.0,
            effects: Vec::new(),
        }
    }

    #[cfg(test)]
    pub fn area(&self) -> WidgetId {
        self.area
    }

    /// The panel for the shell. The chosen strip's name gets the keyboard.
    pub fn panel(&self) -> Panel {
        Panel {
            id: self.area,
            focus: self.strips[self.chosen].name,
            tools: Vec::new(),
        }
    }

    #[cfg(test)]
    pub fn strip(&self, place: usize) -> StripIds {
        self.strips[place]
    }

    #[cfg(test)]
    pub fn main(&self) -> MainIds {
        self.main
    }

    /// The volume and pan of every strip, with its place, and the main volume.
    pub fn knob_controls(&self) -> impl Iterator<Item = (WidgetId, Target, Option<usize>)> {
        let strips = self.strips.iter().take(self.ids.len()).enumerate();
        let strips = strips.flat_map(|(place, strip)| {
            [
                (strip.fader, Target::TrackVolume, Some(place)),
                (strip.pan, Target::TrackPan, Some(place)),
            ]
        });
        strips.chain([(self.main.fader, Target::MainVolume, None)])
    }

    /// Shows how the song is listened to, on the Listen button and in its menu.
    pub fn show_hearing(&self, tree: &mut Tree, hearing: Hearing) {
        let listen = get::<MenuButton>(tree, self.main.listen);
        listen.set_items(listen_items(hearing));
        let choice = CHOICES.iter().find(|(one, ..)| *one == hearing.listening);
        let face = match (choice, hearing.dim) {
            (Some((Listening::Normal, ..)), true) | (None, true) => "Dim".into(),
            (Some((_, _, face)), true) => format!("{face}, dim"),
            (Some((_, _, face)), false) => (*face).into(),
            (None, false) => "Listen".into(),
        };
        listen.set_face(face);
    }

    /// Shows the song's tracks as they are now.
    pub fn show(
        &mut self,
        tree: &mut Tree,
        song: &Song,
        chosen: TrackId,
        solo: &BTreeSet<TrackId>,
        can_paste: bool,
        main_shown: bool,
    ) {
        *get::<Button>(tree, self.main.name) = main_button(main_shown);
        *get::<Button>(tree, self.main.compare) = compare_button(song.main_effects_on());
        let ids: Vec<_> = song.tracks().map(|(id, _)| id).collect();
        if ids != self.ids {
            self.move_levels(tree, &ids);
        }
        let place = ids.iter().position(|id| *id == chosen).unwrap_or(0);
        let reveal = place != self.chosen || ids != self.ids;
        (self.ids, self.chosen) = (ids, place);
        self.effects.resize_with(self.ids.len(), Vec::new);
        for ((strip, effects), (id, track)) in
            self.strips.iter().zip(&mut self.effects).zip(song.tracks())
        {
            show_names(effects, track);
            strip.effects.show(tree, effects, can_paste);
            let info = track.info();
            let name = get::<Name>(tree, strip.name);
            name.show(info, !is_heard(solo, id, info));
            get::<Pan>(tree, strip.pan)
                .0
                .set_value(f64::from(info.pan) * 100.0);
            let mute = mute_button(info.muted).width(BUTTON);
            *get::<Button>(tree, strip.mute) = mute;
            *get::<Button>(tree, strip.solo) = solo_button(solo.contains(&id));
            get::<Fader>(tree, strip.fader).set_value(info.volume_db.into());
        }
        get::<Fader>(tree, self.main.fader).set_value(song.main_volume_db().into());
        let strips = get::<Strips>(tree, self.strips_area);
        strips.count = self.ids.len();
        strips.effects = self.effects.iter().map(Vec::len).collect();
        strips.chosen = self.chosen;
        strips.colors = song.tracks().map(|(_, track)| track.info().color).collect();
        strips.values = song
            .tracks()
            .map(|(_, track)| value_text(track.info().volume_db))
            .collect();
        if reveal {
            strips.reveal = Some(self.chosen);
        }
        get::<Area>(tree, self.area).value = value_text(song.main_volume_db());
    }

    /// A meter goes with its track to another place.
    fn move_levels(&self, tree: &mut Tree, ids: &[TrackId]) {
        let old: Vec<_> = self
            .ids
            .iter()
            .zip(&self.strips)
            .map(|(id, strip)| (*id, get::<Meter>(tree, strip.meter).levels))
            .collect();
        for (id, strip) in ids.iter().zip(&self.strips) {
            let levels = old.iter().find(|(other, _)| other == id);
            get::<Meter>(tree, strip.meter).levels =
                levels.map_or_else(Levels::default, |(_, levels)| *levels);
        }
    }

    /// What an action asks for, if the widget is one of these.
    pub fn respond(&self, id: WidgetId, action: &Action) -> Option<Request> {
        if id == self.main.fader {
            return match action {
                Action::ValueChanged(db) => Some(Request::MainVolume(*db as f32)),
                _ => None,
            };
        }
        if id == self.main.name {
            return (*action == Action::Pressed).then_some(Request::ChooseMain);
        }
        if id == self.main.listen {
            return match action {
                Action::Chosen(item) => Some(Request::Listen(*item)),
                _ => None,
            };
        }
        if id == self.main.compare {
            return (*action == Action::Pressed).then_some(Request::CompareMain);
        }
        if id == self.main.peak {
            return (*action == Action::Pressed).then_some(Request::ClearPeak);
        }
        if id == self.main.meter {
            return (*action == Action::Pressed).then_some(Request::ClearMainMark);
        }
        if id == self.strips_area {
            return match action {
                Action::Selected(place) => Some(Request::Choose(*place)),
                _ => None,
            };
        }
        let (place, strip) = self.strip_of(id)?;
        if let Some(asked) = self.respond_effect(place, id, action) {
            return Some(Request::Effect(place, asked));
        }
        match *action {
            Action::Selected(_) if id == strip.name => Some(Request::Choose(place)),
            Action::ValueChanged(by) if id == strip.name => Some(Request::Step(by as isize)),
            Action::Pressed if id == strip.mute => Some(Request::Mute(place)),
            Action::Pressed if id == strip.solo => Some(Request::Solo(place)),
            Action::Pressed if id == strip.meter => Some(Request::ClearMark(place)),
            Action::ValueChanged(db) if id == strip.fader => {
                Some(Request::Volume(place, db as f32))
            }
            Action::ValueChanged(pan) if id == strip.pan => {
                Some(Request::Pan(place, (pan / 100.0) as f32))
            }
            Action::Submitted if id == strip.pan => Some(Request::Pan(place, 0.0)),
            _ => None,
        }
    }

    fn respond_effect(&self, place: usize, id: WidgetId, action: &Action) -> Option<Asked> {
        let ids = &self.strips[place].effects;
        let count = self.effects.get(place).map_or(0, Vec::len);
        if let Action::Chosen(item) = *action {
            return ids.chosen(id, item, count).map(|chosen| match chosen {
                Chosen::Open(row) => Asked::Open(row),
                Chosen::Switch(row) => Asked::Switch(row),
                Chosen::Add(kind) => Asked::Add(kind),
                Chosen::Paste => Asked::Paste,
            });
        }
        if let Some(row) = ids.dots.iter().position(|dot| *dot == id) {
            return (*action == Action::Pressed).then_some(Asked::Switch(row));
        }
        let row = ids.names.iter().position(|name| *name == id)?;
        match *action {
            Action::Pressed => Some(Asked::Open(row)),
            Action::Lifted(_) => Some(Asked::Lift(row)),
            Action::Dropped(done) => Some(Asked::Drop(row, done)),
            Action::PointStepped(_, step) => Some(Asked::Step(row, step)),
            _ => None,
        }
    }

    /// The effect at this place of the track in this strip.
    pub fn effect(&self, place: usize, row: usize) -> Option<&Fx> {
        self.effects.get(place)?.get(row)
    }

    /// The strip under this point, and the line of its list that the point is nearest.
    pub fn drop_at(&self, tree: &Tree, point: [f32; 2]) -> Option<(usize, usize)> {
        let area = tree.rect(self.strips_area);
        if !area.contains(point) {
            return None;
        }
        let strips = tree.get::<Strips>(self.strips_area)?;
        let along = point[0] - area.x + strips.scroll;
        let place = (along / PITCH).floor() as usize;
        let row = ((point[1] - area.y - NAME) / fx::ROW).floor().max(0.0) as usize;
        (place < self.ids.len()).then_some((place, row))
    }

    /// Where the strip at this place is, as far as it shows.
    pub fn strip_area(&self, tree: &Tree, place: usize) -> Rect {
        let area = tree.rect(self.strips_area);
        let scroll = tree
            .get::<Strips>(self.strips_area)
            .map_or(0.0, |s| s.scroll);
        let left = area.x + place as f32 * PITCH - scroll;
        let from = left.max(area.x);
        let width = ((left + STRIP).min(area.x + area.w) - from).max(0.0);
        Rect::new(from, area.y, width, area.h)
    }

    /// The control of a line, such as to give it the keyboard again after it has moved.
    pub fn effect_name(&self, place: usize, row: usize) -> Option<WidgetId> {
        self.strips[place].effects.names.get(row).copied()
    }

    /// The menu that holds the effects past the last line.
    pub fn effect_more(&self, place: usize) -> WidgetId {
        self.strips[place].effects.more
    }

    fn strip_of(&self, id: WidgetId) -> Option<(usize, &StripIds)> {
        let mut strips = self.strips.iter().enumerate();
        strips.find(|(_, strip)| strip.all().any(|other| other == id))
    }

    /// Whether Tab passes this by, because it belongs to a track that is not chosen.
    pub fn is_skipped(&self, id: WidgetId) -> bool {
        self.strip_of(id)
            .is_some_and(|(place, _)| place != self.chosen)
    }

    /// The name in the strip at this place.
    pub fn name(&self, place: usize) -> WidgetId {
        self.strips[place].name
    }

    /// Scrolls just far enough to show the chosen strip, at the next layout.
    pub fn reveal(&self, tree: &mut Tree) {
        get::<Strips>(tree, self.strips_area).reveal = Some(self.chosen);
    }

    /// Takes in the levels of each track and of the song, and lets the bars fall. Returns
    /// whether anything changed.
    pub fn hear(
        &mut self,
        tree: &mut Tree,
        now: Instant,
        mut track: impl FnMut(TrackId) -> [f32; 2],
        main: [f32; 2],
    ) -> bool {
        let mut changed = false;
        for (id, strip) in self.ids.iter().zip(&self.strips) {
            changed |= get::<Meter>(tree, strip.meter).levels.hear(track(*id), now);
        }
        changed |= get::<Meter>(tree, self.main.meter).levels.hear(main, now);
        let loudest = main[0].max(main[1]);
        if loudest > self.peak {
            self.peak = loudest;
            get::<Peak>(tree, self.main.peak).show(loudest);
            changed = true;
        }
        changed
    }

    /// Whether a bar is still up, so that it has to come down.
    pub fn is_moving(&self, tree: &Tree) -> bool {
        let meters = self.strips.iter().take(self.ids.len());
        let mut meters = meters.map(|strip| strip.meter).chain([self.main.meter]);
        meters.any(|id| {
            let meter = tree.get::<Meter>(id);
            meter.is_some_and(|meter| meter.levels.is_up())
        })
    }

    pub fn has_peak(&self) -> bool {
        self.peak > 0.0
    }

    /// Forgets the highest level of the song, and its mark.
    pub fn clear_peak(&mut self, tree: &mut Tree) {
        self.peak = 0.0;
        get::<Peak>(tree, self.main.peak).show(0.0);
        self.clear_main_mark(tree);
    }

    /// Forgets the peak and every mark, such as when the song starts to play.
    pub fn clear_peaks(&mut self, tree: &mut Tree) {
        self.clear_peak(tree);
        for place in 0..self.strips.len() {
            self.clear_mark(tree, place);
        }
    }

    pub fn clear_mark(&self, tree: &mut Tree, place: usize) {
        get::<Meter>(tree, self.strips[place].meter).levels.unmark();
    }

    pub fn clear_main_mark(&self, tree: &mut Tree) {
        get::<Meter>(tree, self.main.meter).levels.unmark();
    }
}

fn get<W: Widget>(tree: &mut Tree, id: WidgetId) -> &mut W {
    tree.get_mut(id).expect("the mixer added this widget")
}

/// Keeps the list of a strip up to date. Names are only worked out when the effects change.
fn show_names(effects: &mut Vec<Fx>, track: &Track) {
    let row: Vec<_> = track.effects().collect();
    let same = effects.len() == row.len()
        && effects.iter().zip(&row).all(|(old, (id, effect))| {
            old.id == *id && old.kind == effect.kind() && old.on == effect.is_on()
        });
    if same {
        return;
    }
    let names = effect_row::names(&row, track.kind() == Track::SYNTH);
    *effects = row
        .iter()
        .zip(names)
        .map(|(&(id, effect), name): (&(DeviceId, _), _)| Fx {
            id,
            kind: effect.kind().to_owned(),
            name,
            on: effect.is_on(),
        })
        .collect();
}

/// A volume as a strip shows it, such as "−6.0" or "Off".
fn value_text(db: f32) -> String {
    let text = control::shown(db.into(), "dB", true);
    text.trim_end_matches(" dB").to_owned()
}

/// The highest level as Main shows it, such as "Peak −2.1".
fn peak_text(peak: f32) -> String {
    if peak <= 0.0 {
        return String::new();
    }
    let db = control::shown(f64::from(20.0 * peak.log10()), "dB", false);
    let db = db.trim_end_matches(" dB");
    let plus = if peak > 1.0 { "+" } else { "" };
    format!("Peak {plus}{db}")
}

/// The name of the whole song, which is lit while its effects show.
fn main_button(shown: bool) -> Button {
    let button = Button::new("Main").width(MAIN - 16.0).quiet();
    let button = button.about("Show the effects on the whole song, on the Sound tab.");
    if shown {
        button
            .named("Effects on the whole song, which show")
            .primary()
    } else {
        button.named("Effects on the whole song")
    }
}

/// Lit while the sound passes the effects on the whole song.
fn compare_button(effects_on: bool) -> Button {
    let button = Button::new("Before").width(MAIN - 16.0).quiet();
    let button = button
        .about("Before and after: turns all of Main's effects off, or on again, to compare them.");
    if effects_on {
        button.named("Hear the song before its effects")
    } else {
        button.named("Hear the song after its effects").primary()
    }
}

/// Lit while the track is soloed.
fn solo_button(on: bool) -> Button {
    let button = Button::new("S").width(BUTTON).quiet();
    let button =
        button.about("Solo: hear only the tracks that have it on. Press it again to stop.");
    if on {
        button.named("Stop soloing").primary()
    } else {
        button.named("Solo")
    }
}

/// Text in the middle of an area.
fn centred(scene: &mut Scene, text: &TextLayout, area: Rect, color: fq_gfx::Color) {
    let spare = (area.w - text.width()).max(0.0);
    let area = Rect::new(area.x + spare / 2.0, area.y, text.width(), area.h);
    draw_text(scene, text, area, color);
}

/// The whole tab: the strips, and Main at the right.
#[derive(Default)]
struct Area {
    value: String,
    shaped: Option<(String, TextLayout)>,
    listed: bool,
}

impl Widget for Area {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        let [strips, name, listen, compare, fader, peak, meter] = ctx.children()[..] else {
            return max;
        };
        let main = max.w - MARGIN - MAIN;
        let width = (main - BEFORE_MAIN - MARGIN).max(0.0);
        ctx.layout_child(strips, Size::new(width, max.h));
        ctx.place_child(strips, MARGIN, 0.0);
        let rows = Rows::of(max.h);
        self.listed = rows.listed;
        let height = rows.height(max.h);
        ctx.layout_child(name, Size::new(MAIN - 16.0, NAME));
        ctx.place_child(name, main + 8.0, 0.0);
        // Where the other strips have their pan.
        ctx.layout_child(listen, Size::new(MAIN - 16.0, PAN));
        ctx.place_child(listen, main + 8.0, rows.pan);
        // Where the other strips have Mute and Solo.
        let buttons = rows.pan + PAN + (BUTTONS - look::CONTROL_HEIGHT) / 2.0;
        ctx.layout_child(compare, Size::new(MAIN - 16.0, look::CONTROL_HEIGHT));
        ctx.place_child(compare, main + 8.0, buttons);
        let left = main + (MAIN - PAIR) / 2.0;
        ctx.layout_child(fader, Size::new(fader::WIDTH, height));
        ctx.place_child(fader, left, rows.top);
        ctx.layout_child(meter, Size::new(meter::WIDTH, height));
        ctx.place_child(meter, left + fader::WIDTH + APART, rows.top);
        ctx.layout_child(peak, Size::new(MAIN, VALUE));
        // Where the line below the value is taken, it goes below the name.
        let below_name = if rows.listed { max.h - VALUE } else { NAME };
        ctx.place_child(peak, main, below_name);
        if self
            .shaped
            .as_ref()
            .is_none_or(|(value, _)| *value != self.value)
        {
            let value = ctx.text.layout(&self.value, look::SMALL_TEXT, None);
            self.shaped = Some((self.value.clone(), value));
        }
        max
    }

    fn event(&mut self, _: &mut EventCtx, _: &Event) -> Handled {
        Handled::No
    }

    fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        let theme = ctx.theme();
        let area = ctx.rect();
        let main = area.x + area.w - MARGIN - MAIN;
        let line = Rect::new(main - BEFORE_MAIN / 2.0, area.y, LINE, area.h);
        scene.fill(line, 0.0, theme.field_edge());
        if let Some((_, value)) = &self.shaped {
            let bottom = if self.listed { BOTTOM } else { VALUE };
            let below = Rect::new(main, area.y + area.h - bottom, MAIN, VALUE);
            centred(scene, value, below, theme.text());
        }
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::GenericContainer);
    }
}

/// The strips, which scroll sideways. Behind their controls it draws the chosen one, the
/// lines between them and their values.
///
/// A press on an empty part of a strip sends [`Action::Selected`] with its place.
#[derive(Default)]
struct Strips {
    count: usize,
    chosen: usize,
    colors: Vec<u8>,
    values: Vec<String>,
    shaped: Vec<(String, TextLayout)>,
    /// How far the first strip is to the left of the view.
    scroll: f32,
    /// A strip to bring into view at the next layout.
    reveal: Option<usize>,
    /// How many effects each track has.
    effects: Vec<usize>,
    /// Whether each effect has a line of its own, as at the last layout.
    listed: bool,
}

impl Strips {
    /// The most that it can scroll in this width.
    fn most(&self, width: f32) -> f32 {
        (self.count as f32 * PITCH - BETWEEN - width).max(0.0)
    }

    /// Scrolls just far enough to show what is between these, from the left of the view.
    fn show(&mut self, left: f32, right: f32, width: f32) {
        let by = left.min(0.0) + (right - width).max(0.0).min(left.max(0.0));
        self.scroll = (self.scroll + by).clamp(0.0, self.most(width));
    }
}

impl Widget for Strips {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        ctx.clip_children();
        if let Some(place) = self.reveal.take() {
            let left = place as f32 * PITCH - self.scroll;
            self.show(left, left + STRIP, max.w);
        }
        self.scroll = self.scroll.clamp(0.0, self.most(max.w));
        let rows = Rows::of(max.h);
        self.listed = rows.listed;
        let height = rows.height(max.h);
        let children = ctx.children();
        for (place, strip) in children.chunks(EACH).enumerate().take(self.count) {
            let x = place as f32 * PITCH - self.scroll;
            if x + STRIP <= 0.0 || x >= max.w {
                continue;
            }
            let [name, ref effects @ .., pan, mute, solo, fader, meter] = *strip else {
                continue;
            };
            let count = self.effects.get(place).copied().unwrap_or(0);
            let mut put = |id, left, top, w, h| {
                ctx.layout_child(id, Size::new(w, h));
                ctx.place_child(id, x + left, top);
            };
            put(name, 0.0, 0.0, STRIP, NAME);
            let (lines, menus) = effects.split_at(2 * fx::SHOWN);
            let [more, add, fold] = *menus else {
                continue;
            };
            if rows.listed {
                let shown = count.min(fx::SHOWN);
                let lines = lines.chunks(2).take(shown);
                for (line, pair) in lines.enumerate() {
                    let top = NAME + line as f32 * fx::ROW;
                    put(pair[0], 0.0, top, fx::DOT, fx::ROW);
                    put(pair[1], fx::DOT, top, STRIP - fx::DOT, fx::ROW);
                }
                let mut top = NAME + shown as f32 * fx::ROW;
                if count > fx::SHOWN {
                    put(more, 0.0, top, STRIP, fx::ROW);
                    top += fx::ROW;
                }
                put(add, 0.0, top, STRIP, fx::ROW);
            } else {
                put(fold, 0.0, NAME, STRIP, fx::ROW);
            }
            put(pan, 8.0, rows.pan, STRIP - 16.0, PAN);
            let buttons = (STRIP - 2.0 * BUTTON - BETWEEN) / 2.0;
            let top = rows.pan + PAN + (BUTTONS - look::CONTROL_HEIGHT) / 2.0;
            put(mute, buttons, top, BUTTON, look::CONTROL_HEIGHT);
            let second = buttons + BUTTON + BETWEEN;
            put(solo, second, top, BUTTON, look::CONTROL_HEIGHT);
            let left = (STRIP - PAIR) / 2.0;
            put(fader, left, rows.top, fader::WIDTH, height);
            put(
                meter,
                left + fader::WIDTH + APART,
                rows.top,
                meter::WIDTH,
                height,
            );
        }
        self.shaped.truncate(self.values.len());
        for (place, value) in self.values.iter().enumerate() {
            if self.shaped.get(place).is_none_or(|(old, _)| old != value) {
                let layout = ctx.text.layout(value, look::SMALL_TEXT, None);
                let shaped = (value.clone(), layout);
                if place < self.shaped.len() {
                    self.shaped[place] = shaped;
                } else {
                    self.shaped.push(shaped);
                }
            }
        }
        max
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) -> Handled {
        let width = ctx.size().w;
        match *event {
            Event::Scroll { delta, .. } => {
                // A wheel that only goes up and down moves them too.
                let by = if delta[0] != 0.0 { delta[0] } else { delta[1] };
                let scroll = (self.scroll + by).clamp(0.0, self.most(width));
                if scroll == self.scroll {
                    return Handled::No;
                }
                self.scroll = scroll;
                ctx.redraw();
            }
            Event::PointerDown { point, .. } => {
                let along = point[0] + self.scroll;
                let place = (along / PITCH).floor() as usize;
                if place >= self.count || along - place as f32 * PITCH >= STRIP {
                    return Handled::No;
                }
                ctx.emit(Action::Selected(place));
            }
            Event::ShowArea { area } => {
                self.show(area.x, area.x + area.w, width);
            }
            _ => return Handled::No,
        }
        Handled::Yes
    }

    fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        let theme = ctx.theme();
        let area = ctx.rect();
        let left = |place: usize| area.x + place as f32 * PITCH - self.scroll;
        let seen = |x: f32| x + PITCH > area.x && x < area.x + area.w;
        // Only what is inside the view, so that nothing draws over Main.
        let inside = |x: f32, w: f32| {
            let from = x.max(area.x);
            Rect::new(from, area.y, (x + w).min(area.x + area.w) - from, area.h)
        };
        if self.chosen < self.count && seen(left(self.chosen)) {
            let row = inside(left(self.chosen), STRIP);
            if row.w > 0.0 {
                scene.fill(row, 0.0, theme.chosen_row());
            }
        }
        for place in 1..self.count {
            let x = left(place) - (BETWEEN + LINE) / 2.0;
            if x >= area.x && x + LINE <= area.x + area.w {
                let line = Rect::new(x, area.y, LINE, area.h);
                scene.fill(line, 0.0, theme.field_edge());
            }
        }
        let bottom = if self.listed { BOTTOM } else { VALUE };
        for (place, (_, value)) in self.shaped.iter().enumerate() {
            let x = left(place);
            // A value that is partly out of sight would be cut in two.
            if x >= area.x && x + STRIP <= area.x + area.w {
                let below = Rect::new(x, area.y + area.h - bottom, STRIP, VALUE);
                centred(scene, value, below, theme.text());
            }
        }
        for (place, color) in self.colors.iter().enumerate() {
            let x = left(place);
            if x >= area.x && x + EDGE <= area.x + area.w {
                let edge = Rect::new(x, area.y + 4.0, EDGE, NAME - 8.0);
                scene.fill(edge, 0.0, theme.track(*color));
            }
        }
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::GenericContainer);
    }
}

/// A track's name at the top of its strip.
///
/// A press sends [`Action::Selected`], and Left and Right send [`Action::ValueChanged`] with
/// how far along to choose.
#[derive(Default)]
struct Name {
    name: String,
    faint: bool,
    shaped: Option<(TextLayout, f32)>,
}

impl Name {
    fn show(&mut self, info: &TrackInfo, faint: bool) {
        if self.name != info.name {
            self.name.clone_from(&info.name);
            self.shaped = None;
        }
        self.faint = faint;
    }
}

impl Widget for Name {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        ctx.accept_focus();
        let width = max.w - 2.0 * look::BUTTON_PADDING;
        if self.shaped.as_ref().is_none_or(|(_, old)| *old != width) {
            let (_, layout) = shorten(&self.name, look::STRONG_TEXT, width, ctx.text);
            self.shaped = Some((layout, width));
        }
        max
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) -> Handled {
        match *event {
            Event::PointerDown { .. } => {
                ctx.request_focus();
                ctx.emit(Action::Selected(0));
            }
            Event::KeyDown { key, modifiers, .. } if !modifiers.command => {
                let by = match key {
                    Key::Left => -1.0,
                    Key::Right => 1.0,
                    _ => return Handled::No,
                };
                ctx.emit(Action::ValueChanged(by));
            }
            _ => return Handled::No,
        }
        Handled::Yes
    }

    fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        let theme = ctx.theme();
        let area = ctx.rect();
        if let Some((name, _)) = &self.shaped {
            let color = if self.faint {
                theme.faint_text()
            } else {
                theme.text()
            };
            centred(scene, name, area, color);
        }
        if ctx.shows_ring() {
            let inside = Rect::new(area.x + 4.0, area.y + 2.0, area.w - 8.0, area.h - 4.0);
            look::ring(scene, theme, inside, look::NOTE_RADIUS);
        }
    }

    fn pointer_shape(&self, _: Pointing) -> PointerShape {
        PointerShape::Hand
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::Button);
        node.set_label(self.name.as_str());
    }
}

/// Left to right. A double click sends [`Action::Submitted`], to go back to the middle.
struct Pan(Slider);

impl Pan {
    fn new() -> Self {
        let slider = Slider::new("Pan", "", -100.0..=100.0, PAN_STEP, 0.0);
        Self(slider.bare().centered())
    }
}

impl Widget for Pan {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        self.0.layout(ctx, max)
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) -> Handled {
        if let Event::PointerDown { clicks: 2, .. } = event {
            ctx.request_focus();
            ctx.emit(Action::Submitted);
            return Handled::Yes;
        }
        self.0.event(ctx, event)
    }

    fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        self.0.paint(ctx, scene);
    }

    fn pointer_shape(&self, at: Pointing) -> PointerShape {
        self.0.pointer_shape(at)
    }

    fn access(&self, node: &mut accesskit::Node) {
        self.0.access(node);
    }

    fn turn(&mut self) -> Option<&mut dyn Turn> {
        self.0.turn()
    }
}

/// The highest level of the song, in words. It is red when the song is too loud, and a
/// press sends [`Action::Pressed`], to forget it.
#[derive(Default)]
struct Peak {
    text: String,
    loud: bool,
    shaped: Option<(String, TextLayout)>,
}

impl Peak {
    fn show(&mut self, peak: f32) {
        (self.text, self.loud) = (peak_text(peak), peak > 1.0);
    }
}

impl Widget for Peak {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        if !self.text.is_empty() {
            ctx.accept_focus();
        }
        if self
            .shaped
            .as_ref()
            .is_none_or(|(old, _)| *old != self.text)
        {
            let layout = ctx.text.layout(&self.text, look::SMALL_TEXT, None);
            self.shaped = Some((self.text.clone(), layout));
        }
        max
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) -> Handled {
        match *event {
            Event::PointerDown { .. } if !self.text.is_empty() => ctx.emit(Action::Pressed),
            Event::KeyDown {
                key: Key::Enter,
                modifiers,
                repeat: false,
            } if !modifiers.command && !self.text.is_empty() => ctx.emit(Action::Pressed),
            _ => return Handled::No,
        }
        Handled::Yes
    }

    fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        let theme = ctx.theme();
        let area = ctx.rect();
        if let Some((_, text)) = &self.shaped {
            let color = if self.loud {
                theme.recording()
            } else {
                theme.faint_text()
            };
            centred(scene, text, area, color);
        }
        if ctx.shows_ring() {
            look::ring(scene, theme, area, look::NOTE_RADIUS);
        }
    }

    fn pointer_shape(&self, _: Pointing) -> PointerShape {
        if self.text.is_empty() {
            PointerShape::Usual
        } else {
            PointerShape::Hand
        }
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::Button);
        node.set_label(self.text.as_str());
    }
}

#[cfg(test)]
impl Mixer {
    /// Whether a strip's name is faint.
    pub fn is_faint(&self, tree: &Tree, place: usize) -> bool {
        let name = tree.get::<Name>(self.strips[place].name);
        name.expect("this widget is a name").faint
    }

    /// What each track's meter shows, and the peak of the song.
    pub fn heard(&self, tree: &Tree) -> (Vec<[f32; 2]>, f32) {
        let meters = self.strips.iter().take(self.ids.len());
        let shown = meters.map(|strip| tree.get::<Meter>(strip.meter).unwrap().levels.shown().0);
        (shown.collect(), self.peak)
    }

    pub fn peak_text(&self, tree: &Tree) -> String {
        tree.get::<Peak>(self.main.peak).unwrap().text.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_volume_and_a_peak_are_read_as_people_read_them() {
        assert_eq!(value_text(0.0), "0.0");
        assert_eq!(value_text(-4.5), "−4.5");
        assert_eq!(value_text(-60.0), "Off");
        assert_eq!(peak_text(0.0), "");
        assert_eq!(peak_text(0.5), "Peak −6.0");
        assert_eq!(peak_text(1.3), "Peak +2.3");
    }
}
