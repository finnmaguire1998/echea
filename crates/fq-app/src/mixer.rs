//! The Mixer tab: a strip for each track, and one for the whole song.
//!
//! Like the list of tracks, it never changes the song. It shows what the studio tells it to,
//! and turns what people do into [`Request`]s.

use std::{collections::BTreeSet, time::Instant};

use fq_gfx::{Rect, Scene, TextLayout};
use fq_model::{DeviceId, PadId, Song, Track, TrackId, TrackInfo};
use fq_ui::{
    accesskit,
    button::Button,
    fader::{self, Fader},
    icon::Icon,
    look,
    meter::{self, Levels, Meter},
    slider::Slider,
    tree::{
        Action, Event, EventCtx, Handled, Key, LayoutCtx, Modifiers, PaintCtx, PointerShape,
        Pointing, Size, Tree, Widget, WidgetId,
    },
    turn::Turn,
};

use crate::knobs::Target;
use crate::studio::several::Extend;
use crate::{
    control, effect_row,
    late_field::LateField,
    mixer_effects::{self as fx, Chosen, Fx, FxIds},
    shell::{MARGIN, Panel},
    song_area::draw_text,
    track_list::{mute_button, shorten},
};

const STRIP: f32 = 84.0;
const BETWEEN: f32 = 4.0;
const PITCH: f32 = STRIP + BETWEEN;
const MAIN: f32 = 96.0;
/// The strip of a drum pad is narrower than that of a track.
const PAD: f32 = 60.0;
const PAD_PITCH: f32 = PAD + BETWEEN;
const PAD_BUTTON: f32 = 26.0;
/// The arrow beside the name of a drum track.
const ARROW: f32 = 18.0;
/// How many widgets each strip of a pad has.
const PAD_EACH: usize = 6;
/// Before Main.
const BEFORE_MAIN: f32 = 12.0;
const NAME: f32 = 24.0;
const PAN: f32 = 22.0;
const BUTTONS: f32 = 28.0;
const BUTTON: f32 = 32.0;
const VALUE: f32 = 18.0;
/// Where the volume and its meter begin.
const TOP: f32 = NAME + PAN + BUTTONS;
/// The value, and below it the peak of Main, or how early or late a track is.
const BOTTOM: f32 = 2.0 * VALUE;
/// Between a volume and its meter.
const APART: f32 = 4.0;
const PAIR: f32 = fader::WIDTH + APART + meter::WIDTH;
/// The edge in the track's colour.
const EDGE: f32 = 2.0;
const LINE: f32 = 1.0;
/// Pan moves in steps of this many hundredths.
const PAN_STEP: f64 = 1.0;
/// In a low strip the volume's value shares its line, and has this much of the left. How
/// early or late the track is has the rest.
const SHARED: f32 = 34.0;
/// How many widgets each strip has.
const EACH: usize = 8 + fx::WIDGETS;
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
    /// In tenths of a millisecond, below 0 for earlier.
    Late(usize, i16),
    MainVolume(f32),
    /// Forget the highest level of the song.
    ClearPeak,
    /// Remove the mark from the meter of a track.
    ClearMark(usize),
    ClearMainMark,
    /// Something about an effect of the track at this place.
    Effect(usize, Asked),
    /// Open or close the pads of the drum track at this place.
    Fold(usize),
    /// Something about a pad of the drum track at this place.
    Pad(usize, PadId, PadAsked),
}

/// What someone asked of the strip of a drum pad.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PadAsked {
    Choose,
    /// Move the keyboard to the left or right.
    Step(isize),
    Mute,
    Solo,
    Volume(f32),
    /// From -1 on the left to 1 on the right.
    Pan(f32),
    ClearMark,
}

/// The widgets of the strip of a pad.
#[derive(Clone, Copy)]
pub struct PadIds {
    pub name: WidgetId,
    pub pan: WidgetId,
    pub mute: WidgetId,
    pub solo: WidgetId,
    pub fader: WidgetId,
    pub meter: WidgetId,
}

impl PadIds {
    fn all(self) -> [WidgetId; PAD_EACH] {
        [
            self.name, self.pan, self.mute, self.solo, self.fader, self.meter,
        ]
    }
}

/// A pad whose strip shows.
struct Shown {
    place: usize,
    pad: PadId,
}

/// The pads of a drum track, as its strips need them.
#[derive(Clone, Default)]
struct Pads {
    /// Whether the track has any, and so an arrow to open them.
    any: bool,
    /// The value of each open pad, in the order of their notes.
    values: Vec<String>,
}

/// What someone asked of a strip's effects. Effects are given by their place on the track.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Asked {
    Open(usize),
    /// Offer what can be done with it, beside the control that was used.
    Menu(usize, WidgetId),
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
    /// The arrow that opens the pads of a drum track.
    pub fold: WidgetId,
    pub pan: WidgetId,
    pub mute: WidgetId,
    pub solo: WidgetId,
    pub fader: WidgetId,
    /// How early or late the track is.
    pub late: WidgetId,
    pub meter: WidgetId,
    pub effects: FxIds,
}

impl StripIds {
    fn all(&self) -> impl Iterator<Item = WidgetId> {
        let own = [
            self.name, self.fold, self.pan, self.mute, self.solo, self.fader, self.late, self.meter,
        ];
        own.into_iter().chain(self.effects.all())
    }
}

#[derive(Clone, Copy)]
pub struct MainIds {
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
    /// Tracks whose strips are marked until a time, to show where they are.
    marked: Option<(Vec<TrackId>, Instant)>,
    /// The highest level of the song since it started to play, where 1 is full.
    peak: f32,
    /// The effects of the track in each strip.
    effects: Vec<Vec<Fx>>,
    /// The widgets for the strips of pads. They are added when first needed, and used again.
    pads: Vec<PadIds>,
    /// The pads whose strips show, in the order of the widgets above.
    shown: Vec<Shown>,
    /// The drum tracks whose pads are open. It is not part of the song.
    open: BTreeSet<TrackId>,
}

impl Mixer {
    pub fn new(tree: &mut Tree, parent: WidgetId) -> Self {
        let area = tree.add(parent, Area::default());
        let strips_area = tree.add(area, Strips::default());
        let strips = (0..Song::MOST_TRACKS)
            .map(|_| {
                // In the order that Tab follows.
                let name = tree.add(strips_area, Name::default());
                let fold = tree.add(strips_area, fold_button(false));
                let effects = FxIds::new(tree, strips_area);
                StripIds {
                    name,
                    fold,
                    effects,
                    pan: tree.add(strips_area, Pan::new()),
                    mute: tree.add(strips_area, mute_button(false).width(BUTTON)),
                    solo: tree.add(strips_area, solo_button(false)),
                    fader: tree.add(strips_area, Fader::new("Volume", 0.0)),
                    late: tree.add(strips_area, LateField::default()),
                    meter: tree.add(strips_area, Meter::default()),
                }
            })
            .collect();
        let main = MainIds {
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
            pads: Vec::new(),
            shown: Vec::new(),
            open: BTreeSet::new(),
            marked: None,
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

    /// The widgets of the strip of this pad, if it shows.
    #[cfg(test)]
    pub fn pad_strip(&self, pad: PadId) -> Option<PadIds> {
        let slot = self.shown.iter().position(|shown| shown.pad == pad)?;
        Some(self.pads[slot])
    }

    /// The drum tracks whose pads are open.
    pub fn open_pads(&self) -> &BTreeSet<TrackId> {
        &self.open
    }

    /// Shows these tracks as chosen with the chosen one.
    pub fn set_also(&mut self, tree: &mut Tree, song: &Song, also: &BTreeSet<TrackId>) {
        let strips = get::<Strips>(tree, self.strips_area);
        strips.also = song.tracks().map(|(id, _)| also.contains(&id)).collect();
    }

    #[cfg(test)]
    pub fn is_also(&self, tree: &Tree, place: usize) -> bool {
        let strips = tree.get::<Strips>(self.strips_area);
        strips.is_some_and(|strips| strips.also.get(place) == Some(&true))
    }

    /// What Command or Shift asked for at the latest press of this strip's name.
    pub fn extend_held(&self, tree: &Tree, place: usize) -> Option<Extend> {
        let name = tree.get::<Name>(self.strips[place].name);
        name.and_then(|name| Extend::held(name.held))
    }

    /// Whether Shift was held for an arrow on the name at this place.
    pub fn shift_stepped(&self, tree: &Tree, place: usize) -> bool {
        let name = tree.get::<Name>(self.strips[place].name);
        name.is_some_and(|name| name.held.shift)
    }

    /// Marks the strips of these tracks until this time.
    pub fn mark(&mut self, tree: &mut Tree, tracks: Vec<TrackId>, until: Instant) {
        self.marked = Some((tracks, until));
        get::<Strips>(tree, self.strips_area).marked = marks(&self.ids, self.marked.as_ref());
    }

    /// Takes the marks away once their time has passed. Returns whether it did.
    pub fn end_marks(&mut self, tree: &mut Tree, now: Instant) -> bool {
        if self.marked.as_ref().is_none_or(|(_, until)| now < *until) {
            return false;
        }
        self.marked = None;
        get::<Strips>(tree, self.strips_area).marked.clear();
        true
    }

    /// When the marks go, if there are any.
    pub fn marks_end(&self) -> Option<Instant> {
        self.marked.as_ref().map(|(_, until)| *until)
    }

    /// Whether the strip at this place is marked.
    #[cfg(test)]
    pub fn is_marked(&self, tree: &Tree, place: usize) -> bool {
        let strips = tree.get::<Strips>(self.strips_area);
        strips.is_some_and(|strips| strips.marked.get(place) == Some(&true))
    }

    /// Opens or closes the pads of a drum track.
    pub fn toggle_pads(&mut self, id: TrackId) {
        if !self.open.remove(&id) {
            self.open.insert(id);
        }
    }

    /// Closes the pads of every track, such as for another song, whose ids start again.
    pub fn close_pads(&mut self) {
        self.open.clear();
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

    /// Shows the song's tracks as they are now.
    pub fn show(
        &mut self,
        tree: &mut Tree,
        song: &Song,
        chosen: TrackId,
        (solo, solo_pads): (&BTreeSet<TrackId>, &BTreeSet<PadId>),
        can_paste: bool,
    ) {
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
            get::<LateField>(tree, strip.late).set_value(info.late);
        }
        get::<Fader>(tree, self.main.fader).set_value(song.main_volume_db().into());
        let pads = self.show_pads(tree, song, solo_pads);
        let strips = get::<Strips>(tree, self.strips_area);
        strips.count = self.ids.len();
        strips.marked = marks(&self.ids, self.marked.as_ref());
        strips.pads = pads;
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

    /// Puts a strip's widgets to each open pad, and returns what the strips of each track
    /// need to know of them.
    fn show_pads(&mut self, tree: &mut Tree, song: &Song, solo: &BTreeSet<PadId>) -> Vec<Pads> {
        self.open.retain(|id| song.track(*id).is_some());
        let old: Vec<_> = self
            .shown
            .iter()
            .zip(&self.pads)
            .map(|(shown, ids)| (shown.pad, get::<Meter>(tree, ids.meter).levels))
            .collect();
        self.shown.clear();
        let mut all = Vec::new();
        for (place, ((id, track), strip)) in song.tracks().zip(&self.strips).enumerate() {
            let any = track.pads().next().is_some();
            let open = any && self.open.contains(&id);
            *get::<Button>(tree, strip.fold) = fold_button(open);
            let mut values = Vec::new();
            if open {
                let soloed = track.pads().any(|(pad, _)| solo.contains(&pad));
                let mut pads: Vec<_> = track.pads().collect();
                pads.sort_by_key(|(_, pad)| pad.info().note);
                for (pad, found) in pads {
                    let slot = self.shown.len();
                    if slot == self.pads.len() {
                        let ids = self.add_pad(tree);
                        self.pads.push(ids);
                    }
                    let ids = self.pads[slot];
                    let info = found.info();
                    let is_soloed = solo.contains(&pad);
                    let heard = if soloed { is_soloed } else { !info.muted };
                    get::<Name>(tree, ids.name).set(&info.name, !heard);
                    get::<Pan>(tree, ids.pan)
                        .0
                        .set_value(f64::from(info.pan) * 100.0);
                    let mute = mute_button(info.muted).width(PAD_BUTTON);
                    *get::<Button>(tree, ids.mute) = mute;
                    *get::<Button>(tree, ids.solo) = solo_button(is_soloed).width(PAD_BUTTON);
                    get::<Fader>(tree, ids.fader).set_value(info.volume_db.into());
                    let levels = old.iter().find(|(other, _)| *other == pad);
                    get::<Meter>(tree, ids.meter).levels =
                        levels.map_or_else(Levels::default, |(_, levels)| *levels);
                    self.shown.push(Shown { place, pad });
                    values.push(value_text(info.volume_db));
                }
            }
            all.push(Pads { any, values });
        }
        all
    }

    fn add_pad(&self, tree: &mut Tree) -> PadIds {
        let parent = self.strips_area;
        PadIds {
            name: tree.add(parent, Name::default()),
            pan: tree.add(parent, Pan::new()),
            mute: tree.add(parent, mute_button(false).width(PAD_BUTTON)),
            solo: tree.add(parent, solo_button(false).width(PAD_BUTTON)),
            fader: tree.add(parent, Fader::new("Volume", 0.0)),
            meter: tree.add(parent, Meter::default()),
        }
    }

    /// The pad and its widgets that this widget is one of.
    fn pad_of(&self, id: WidgetId) -> Option<(&Shown, PadIds)> {
        let mut pads = self.shown.iter().zip(&self.pads);
        let (shown, ids) = pads.find(|(_, ids)| ids.all().contains(&id))?;
        Some((shown, *ids))
    }

    /// The name in the strip of this pad, if it shows.
    pub fn pad_name(&self, pad: PadId) -> Option<WidgetId> {
        let slot = self.shown.iter().position(|shown| shown.pad == pad)?;
        Some(self.pads[slot].name)
    }

    /// The pads of the track at this place whose strips show, from the left.
    pub fn pads_at(&self, place: usize) -> impl Iterator<Item = PadId> {
        let shown = self.shown.iter().filter(move |shown| shown.place == place);
        shown.map(|shown| shown.pad)
    }

    /// Scrolls just far enough to show the strip of this pad, at the next layout.
    pub fn reveal_pad(&self, tree: &mut Tree, pad: PadId) {
        let slot = self.shown.iter().position(|shown| shown.pad == pad);
        get::<Strips>(tree, self.strips_area).reveal_pad = slot;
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
        if let Some((shown, ids)) = self.pad_of(id) {
            let asked = match *action {
                Action::Selected(_) if id == ids.name => PadAsked::Choose,
                Action::ValueChanged(by) if id == ids.name => PadAsked::Step(by as isize),
                Action::Pressed if id == ids.mute => PadAsked::Mute,
                Action::Pressed if id == ids.solo => PadAsked::Solo,
                Action::Pressed if id == ids.meter => PadAsked::ClearMark,
                Action::ValueChanged(db) if id == ids.fader => PadAsked::Volume(db as f32),
                Action::ValueChanged(pan) if id == ids.pan => PadAsked::Pan((pan / 100.0) as f32),
                Action::Submitted if id == ids.pan => PadAsked::Pan(0.0),
                _ => return None,
            };
            return Some(Request::Pad(shown.place, shown.pad, asked));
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
            Action::Pressed if id == strip.fold => Some(Request::Fold(place)),
            Action::ValueChanged(db) if id == strip.fader => {
                Some(Request::Volume(place, db as f32))
            }
            Action::ValueChanged(pan) if id == strip.pan => {
                Some(Request::Pan(place, (pan / 100.0) as f32))
            }
            Action::Submitted if id == strip.pan => Some(Request::Pan(place, 0.0)),
            Action::ValueChanged(tenths) if id == strip.late => {
                Some(Request::Late(place, tenths as i16))
            }
            _ => None,
        }
    }

    fn respond_effect(&self, place: usize, id: WidgetId, action: &Action) -> Option<Asked> {
        let ids = &self.strips[place].effects;
        let count = self.effects.get(place).map_or(0, Vec::len);
        if let Action::Chosen(item) = *action {
            return ids.chosen(id, item, count).map(|chosen| match chosen {
                Chosen::Menu(row) => Asked::Menu(row, id),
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
        let place = strips.track_at(along)?;
        let row = ((point[1] - area.y - NAME) / fx::ROW).floor().max(0.0) as usize;
        Some((place, row))
    }

    /// Where the strip at this place is, as far as it shows.
    pub fn strip_area(&self, tree: &Tree, place: usize) -> Rect {
        let area = tree.rect(self.strips_area);
        let strips = tree.get::<Strips>(self.strips_area);
        let (start, scroll) = strips.map_or((0.0, 0.0), |s| (s.left(place), s.scroll));
        let left = area.x + start - scroll;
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

    /// Whether this is how early or late a track is, which can be typed.
    pub fn is_late(&self, id: WidgetId) -> bool {
        self.strips.iter().any(|strip| strip.late == id)
    }

    /// Whether Tab passes this by, because it belongs to a track that is not chosen.
    pub fn is_skipped(&self, id: WidgetId) -> bool {
        let strip = self.strip_of(id).map(|(place, _)| place);
        let place = strip.or_else(|| self.pad_of(id).map(|(shown, _)| shown.place));
        place.is_some_and(|place| place != self.chosen)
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
        mut pad: impl FnMut(PadId) -> [f32; 2],
        main: [f32; 2],
    ) -> bool {
        let mut changed = false;
        for (id, strip) in self.ids.iter().zip(&self.strips) {
            changed |= get::<Meter>(tree, strip.meter).levels.hear(track(*id), now);
        }
        for (shown, ids) in self.shown.iter().zip(&self.pads) {
            let level = pad(shown.pad);
            changed |= get::<Meter>(tree, ids.meter).levels.hear(level, now);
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
        let pads = self.pads.iter().take(self.shown.len());
        let meters = meters.map(|strip| strip.meter);
        let mut meters = meters
            .chain(pads.map(|ids| ids.meter))
            .chain([self.main.meter]);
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
        for ids in &self.pads {
            get::<Meter>(tree, ids.meter).levels.unmark();
        }
    }

    pub fn clear_pad_mark(&self, tree: &mut Tree, pad: PadId) {
        let slot = self.shown.iter().position(|shown| shown.pad == pad);
        if let Some(slot) = slot {
            get::<Meter>(tree, self.pads[slot].meter).levels.unmark();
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

/// Which of the tracks, by place, are marked.
fn marks(ids: &[TrackId], marked: Option<&(Vec<TrackId>, Instant)>) -> Vec<bool> {
    let marked = marked.map_or(&[][..], |(tracks, _)| tracks);
    ids.iter().map(|id| marked.contains(id)).collect()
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

/// The arrow on the strip of a drum track.
fn fold_button(open: bool) -> Button {
    let icon = if open { Icon::Unfolded } else { Icon::Folded };
    let button = Button::new("Pads").icon_only(icon).width(ARROW).quiet();
    let button = button.about("Shows a strip for each drum of the kit, or puts them away.");
    if open {
        button.named("Hide the pads")
    } else {
        button.named("Show the pads")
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
    shaped: Option<(String, TextLayout, TextLayout)>,
    listed: bool,
}

impl Widget for Area {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        let [strips, fader, peak, meter] = ctx.children()[..] else {
            return max;
        };
        let main = max.w - MARGIN - MAIN;
        let width = (main - BEFORE_MAIN - MARGIN).max(0.0);
        ctx.layout_child(strips, Size::new(width, max.h));
        ctx.place_child(strips, MARGIN, 0.0);
        let rows = Rows::of(max.h);
        self.listed = rows.listed;
        let height = rows.height(max.h);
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
            .is_none_or(|(value, ..)| *value != self.value)
        {
            let name = ctx.text.layout("Main", look::STRONG_TEXT, None);
            let value = ctx.text.layout(&self.value, look::SMALL_TEXT, None);
            self.shaped = Some((self.value.clone(), name, value));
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
        if let Some((_, name, value)) = &self.shaped {
            centred(
                scene,
                name,
                Rect::new(main, area.y, MAIN, NAME),
                theme.text(),
            );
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
    /// Which strips are marked.
    marked: Vec<bool>,
    /// Which tracks are chosen with the chosen one.
    also: Vec<bool>,
    /// The strip of a pad to bring into view, by its place among those of all tracks.
    reveal_pad: Option<usize>,
    /// The pads of each track.
    pads: Vec<Pads>,
    /// The shaped values of the pads, in the order of their strips.
    shaped_pads: Vec<(String, TextLayout)>,
    /// How many effects each track has.
    effects: Vec<usize>,
    /// Whether each effect has a line of its own, as at the last layout.
    listed: bool,
}

impl Strips {
    /// How many pads of the track at this place have strips.
    fn open(&self, place: usize) -> usize {
        self.pads.get(place).map_or(0, |pads| pads.values.len())
    }

    /// Where the strip of the track at this place begins, before scrolling. The strips of
    /// its pads come right after it.
    fn left(&self, place: usize) -> f32 {
        let before: usize = (0..place).map(|other| self.open(other)).sum();
        place as f32 * PITCH + before as f32 * PAD_PITCH
    }

    /// Where the strip of a pad begins, before scrolling.
    fn pad_left(&self, place: usize, pad: usize) -> f32 {
        self.left(place) + PITCH + pad as f32 * PAD_PITCH
    }

    /// The place of the track whose own strip is at this distance from the first, or in the
    /// gap after it.
    fn track_at(&self, along: f32) -> Option<usize> {
        (0..self.count).find(|place| {
            let from = self.left(*place);
            along < from + PITCH && (along >= from || *place == 0)
        })
    }

    /// The most that it can scroll in this width.
    fn most(&self, width: f32) -> f32 {
        (self.left(self.count) - BETWEEN - width).max(0.0)
    }

    /// Every strip of a pad: its track's place, and its own among that track's.
    fn all_pads(&self) -> impl Iterator<Item = (usize, usize)> {
        (0..self.count).flat_map(|place| (0..self.open(place)).map(move |pad| (place, pad)))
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
            let left = self.left(place) - self.scroll;
            self.show(left, left + STRIP, max.w);
        }
        if let Some((place, pad)) = self
            .reveal_pad
            .take()
            .and_then(|at| self.all_pads().nth(at))
        {
            let left = self.pad_left(place, pad) - self.scroll;
            self.show(left, left + PAD, max.w);
        }
        self.scroll = self.scroll.clamp(0.0, self.most(max.w));
        let rows = Rows::of(max.h);
        self.listed = rows.listed;
        let height = rows.height(max.h);
        let children = ctx.children();
        let (tracks, pads) = children.split_at((Song::MOST_TRACKS * EACH).min(children.len()));
        let slots = self.all_pads().zip(pads.chunks(PAD_EACH));
        for ((place, pad), ids) in slots {
            let x = self.pad_left(place, pad) - self.scroll;
            if x + PAD <= 0.0 || x >= max.w {
                continue;
            }
            let [name, pan, mute, solo, fader, meter] = ids[..] else {
                continue;
            };
            let mut put = |id, left, top, w, h| {
                ctx.layout_child(id, Size::new(w, h));
                ctx.place_child(id, x + left, top);
            };
            put(name, 0.0, 0.0, PAD, NAME);
            put(pan, 4.0, rows.pan, PAD - 8.0, PAN);
            let buttons = (PAD - 2.0 * PAD_BUTTON - BETWEEN) / 2.0;
            let top = rows.pan + PAN + (BUTTONS - look::CONTROL_HEIGHT) / 2.0;
            put(mute, buttons, top, PAD_BUTTON, look::CONTROL_HEIGHT);
            let second = buttons + PAD_BUTTON + BETWEEN;
            put(solo, second, top, PAD_BUTTON, look::CONTROL_HEIGHT);
            let left = (PAD - PAIR) / 2.0;
            put(fader, left, rows.top, fader::WIDTH, height);
            let right = left + fader::WIDTH + APART;
            put(meter, right, rows.top, meter::WIDTH, height);
        }
        for (place, strip) in tracks.chunks(EACH).enumerate().take(self.count) {
            let x = self.left(place) - self.scroll;
            if x + STRIP <= 0.0 || x >= max.w {
                continue;
            }
            let [
                name,
                fold,
                ref effects @ ..,
                pan,
                mute,
                solo,
                fader,
                late,
                meter,
            ] = *strip
            else {
                continue;
            };
            let count = self.effects.get(place).copied().unwrap_or(0);
            let mut put = |id, left, top, w, h| {
                ctx.layout_child(id, Size::new(w, h));
                ctx.place_child(id, x + left, top);
            };
            if self.pads.get(place).is_some_and(|pads| pads.any) {
                put(name, 0.0, 0.0, STRIP - ARROW, NAME);
                put(fold, STRIP - ARROW, 0.0, ARROW, NAME);
            } else {
                put(name, 0.0, 0.0, STRIP, NAME);
            }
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
            if rows.listed {
                put(late, 8.0, max.h - VALUE, STRIP - 16.0, VALUE);
            } else {
                put(late, SHARED, max.h - VALUE, STRIP - SHARED, VALUE);
            }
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
        let values = self.pads.iter().flat_map(|pads| &pads.values);
        let mut count = 0;
        for (place, value) in values.enumerate() {
            let same = self
                .shaped_pads
                .get(place)
                .is_some_and(|(old, _)| old == value);
            if !same {
                let layout = ctx.text.layout(value, look::SMALL_TEXT, None);
                let shaped = (value.clone(), layout);
                if place < self.shaped_pads.len() {
                    self.shaped_pads[place] = shaped;
                } else {
                    self.shaped_pads.push(shaped);
                }
            }
            count = place + 1;
        }
        self.shaped_pads.truncate(count);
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
                let on_track = (0..self.count).find(|place| {
                    let from = self.left(*place);
                    // An empty part of a pad's strip chooses its track too.
                    let pads = self.open(*place) as f32 * PAD_PITCH;
                    along >= from && along < from + STRIP + pads
                });
                let Some(place) = on_track else {
                    return Handled::No;
                };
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
        let left = |place: usize| area.x + self.left(place) - self.scroll;
        let seen = |x: f32| x + PITCH > area.x && x < area.x + area.w;
        // Only what is inside the view, so that nothing draws over Main.
        let inside = |x: f32, w: f32| {
            let from = x.max(area.x);
            Rect::new(from, area.y, (x + w).min(area.x + area.w) - from, area.h)
        };
        // The strips of a drum track's pads stand on ground in its colour.
        for (place, color) in self.colors.iter().enumerate() {
            if self.open(place) == 0 {
                continue;
            }
            let x = left(place) + STRIP;
            let ground = inside(x, self.open(place) as f32 * PAD_PITCH);
            if ground.w > 0.0 {
                scene.fill(ground, 0.0, theme.loudness(*color));
            }
        }
        let bottom = if self.listed { BOTTOM } else { VALUE };
        let pads = self.all_pads().zip(&self.shaped_pads);
        for ((place, pad), (_, value)) in pads {
            let x = area.x + self.pad_left(place, pad) - self.scroll;
            if x >= area.x && x + PAD <= area.x + area.w {
                let below = Rect::new(x, area.y + area.h - bottom, PAD, VALUE);
                centred(scene, value, below, theme.text());
            }
        }
        // The others that are chosen are shaded like it, under what the strips say.
        for (place, _) in self.also.iter().enumerate().filter(|(_, on)| **on) {
            let row = inside(left(place), STRIP);
            if row.w > 0.0 && place != self.chosen {
                scene.fill(row, 0.0, theme.chosen_row());
            }
        }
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
        for (place, (_, value)) in self.shaped.iter().enumerate() {
            let x = left(place);
            // A value that is partly out of sight would be cut in two.
            if x >= area.x && x + STRIP <= area.x + area.w {
                let width = if self.listed { STRIP } else { SHARED };
                let below = Rect::new(x, area.y + area.h - bottom, width, VALUE);
                centred(scene, value, below, theme.text());
            }
        }
        // A frame in the accent colour around each marked strip, as far as it shows.
        for (place, _) in self.marked.iter().enumerate().filter(|(_, on)| **on) {
            let frame = inside(left(place), STRIP);
            if frame.w > 0.0 {
                look::ring(scene, theme, frame, look::RADIUS);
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
    /// What was held for the latest press or key.
    held: Modifiers,
    name: String,
    faint: bool,
    shaped: Option<(TextLayout, f32)>,
}

impl Name {
    fn show(&mut self, info: &TrackInfo, faint: bool) {
        self.set(&info.name, faint);
    }

    fn set(&mut self, name: &str, faint: bool) {
        if self.name != name {
            name.clone_into(&mut self.name);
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
            Event::PointerDown { modifiers, .. } => {
                self.held = modifiers;
                ctx.request_focus();
                ctx.emit(Action::Selected(0));
            }
            Event::KeyDown { key, modifiers, .. } if !modifiers.command => {
                self.held = modifiers;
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

    /// The name that the strip of a pad shows.
    pub fn pad_text(&self, tree: &Tree, pad: PadId) -> String {
        let name = tree.get::<Name>(self.pad_name(pad).expect("it has a strip"));
        name.expect("this widget is a name").name.clone()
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
