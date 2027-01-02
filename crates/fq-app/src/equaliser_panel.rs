//! The panel of the Equaliser: up to eight points on one picture, and a sentence, icons and
//! dials that are about the chosen one.
//!
//! It is laid out as the [filter's panel](crate::filter_panel) is. Which point is chosen and
//! whether it is listened to are never part of the song.

use fq_devices::equaliser::{
    ID, LEVEL, POINTS, Point, frequency, gain, on, response, shape, width,
};
use fq_engine::device::{DeviceDescriptor, ParameterDescriptor, ParameterId, ParameterKind};
use fq_model::{Command, DeviceId, Sound};
use fq_ui::{
    button::Button,
    dial::{ARROW, Dial, DialRange},
    graph::{self, Drawing, Graph},
    tree::{Action, Tree, WidgetId},
};

use crate::{
    control::{Cell, Control, dial_range, with_unit},
    filter_panel::{Curve, Parts, Sentence, dim_types, mark_type},
    pictures::{self, CURVE_RATE, MARKS},
    sound_panel::Shown,
};

const LABEL: &str = "Equaliser";
const EMPTY: &str = "Double-click the picture to add a point";
const FULL: &str = "8 points is the most for now";
const NOTHING: &str = "Changes nothing yet";
const LISTEN: &str = "Listen";
/// The same as what the device says about it, but for the point that is chosen.
const LISTEN_HELP: &str = "Hear only the part of the sound that this point is about.";
/// What the menu calls the same as a double click on the picture.
pub const ADD: &str = "Add a point";

/// How far the picture goes up and down, in dB.
const MOST_DB: f32 = 20.0;
const HEIGHTS: &[(f32, &str)] = &[(0.8, "+12"), (0.5, ""), (0.2, "−12")];
/// The height of 0 dB.
const MIDDLE: f32 = 0.5;
/// Enough for a narrow point between two steps.
const STEPS: usize = 320;
/// Where the first point goes if it is not put anywhere.
const FIRST_HERTZ: f32 = 1_000.0;
/// How far to scroll for the whole range of a width.
const SCROLL: f64 = 500.0;
/// The dials of a point that is not there.
const NONE: usize = POINTS;

/// What the types of a point do, in the order of the device's list.
struct Type {
    /// Before the frequency, such as "around".
    place: &'static str,
    /// It can be turned up or down. The others take their part of the sound away.
    has_gain: bool,
    has_width: bool,
    /// On a field of 26 x 16 points, from the top left.
    curve: Curve,
}

const TYPES: [Type; 6] = [
    Type {
        place: "around",
        has_gain: true,
        has_width: true,
        curve: &[
            [0.0, 12.0],
            [6.0, 12.0],
            [9.0, 10.0],
            [11.0, 5.0],
            [13.0, 3.0],
            [15.0, 5.0],
            [17.0, 10.0],
            [20.0, 12.0],
            [26.0, 12.0],
        ],
    },
    Type {
        place: "below",
        has_gain: true,
        has_width: false,
        curve: &[
            [0.0, 4.0],
            [7.0, 4.0],
            [10.0, 5.0],
            [15.0, 11.0],
            [18.0, 12.0],
            [26.0, 12.0],
        ],
    },
    Type {
        place: "above",
        has_gain: true,
        has_width: false,
        curve: &[
            [0.0, 12.0],
            [8.0, 12.0],
            [11.0, 11.0],
            [16.0, 5.0],
            [19.0, 4.0],
            [26.0, 4.0],
        ],
    },
    Type {
        place: "below",
        has_gain: false,
        has_width: false,
        curve: &[
            [1.0, 15.0],
            [3.0, 9.0],
            [6.0, 5.0],
            [10.0, 4.0],
            [26.0, 4.0],
        ],
    },
    Type {
        place: "above",
        has_gain: false,
        has_width: false,
        curve: &[
            [0.0, 4.0],
            [16.0, 4.0],
            [20.0, 5.0],
            [23.0, 9.0],
            [25.0, 15.0],
        ],
    },
    Type {
        place: "around",
        has_gain: false,
        has_width: true,
        curve: &[
            [0.0, 4.0],
            [7.0, 4.0],
            [10.0, 5.0],
            [13.0, 15.0],
            [16.0, 5.0],
            [19.0, 4.0],
            [26.0, 4.0],
        ],
    },
];

fn type_of(point: Point) -> &'static Type {
    // The control allows no other numbers.
    &TYPES[(point.shape as usize).min(TYPES.len() - 1)]
}

/// The points of a sound, each at its own number.
fn points_of(shown: &Shown, sound: &Sound) -> [Option<Point>; POINTS] {
    std::array::from_fn(|place| {
        let value = |id| shown.value(sound, id);
        (value(on(place)) >= 0.5).then(|| Point {
            shape: value(shape(place)),
            hertz: value(frequency(place)),
            gain_db: value(gain(place)),
            octaves: value(width(place)),
        })
    })
}

/// Where a point is in the picture.
fn place_in(point: Point) -> [f32; 2] {
    let db = if type_of(point).has_gain {
        point.gain_db
    } else {
        0.0
    };
    [pictures::across(point.hertz), height(db)]
}

fn height(db: f32) -> f32 {
    (MIDDLE + db / (2.0 * MOST_DB)).clamp(0.0, 1.0)
}

fn db_at(height: f32) -> f32 {
    pictures::rounded((height - MIDDLE) * 2.0 * MOST_DB)
}

/// The line of all the points together, exactly as it is heard, without Level.
fn draw(points: &[Point]) -> Drawing {
    let heard = response(points, CURVE_RATE);
    let middles = points.iter().map(|point| point.hertz);
    let line = pictures::curve(STEPS, middles, |hertz| height(heard(hertz)));
    Drawing::Level(line, MIDDLE)
}

/// What a point does, in words.
fn says(point: Point, hertz: &str) -> String {
    let kind = type_of(point);
    let place = kind.place;
    if !kind.has_gain {
        return format!("Removes {place} {hertz}");
    }
    let db = format!("{:.1}", point.gain_db.abs());
    let db = db.strip_suffix(".0").unwrap_or(&db);
    if db == "0" {
        return NOTHING.into();
    }
    let way = if point.gain_db > 0.0 { "up" } else { "down" };
    format!("Turns {way} {db} dB {place} {hertz}")
}

fn parameter(device: &DeviceDescriptor, id: ParameterId) -> &ParameterDescriptor {
    let mut all = device.parameters.iter();
    all.find(|parameter| parameter.id == id)
        .expect("the device has this control")
}

/// What a dial about no point shows, so that nothing on it looks turned.
fn at_rest(range: DialRange) -> f64 {
    0.0_f64.max(range.min)
}

fn listen_button(on: bool) -> Button {
    let button = Button::new(LISTEN).about(LISTEN_HELP);
    if on { button.primary() } else { button }
}

/// What came of an action on the panel.
#[derive(Default)]
pub struct Followed {
    pub edits: Vec<Command>,
    /// The keyboard goes to what [`Panel::focus`] says, once the song shows.
    pub moves_focus: bool,
    /// Listen was pressed.
    pub listens: bool,
    /// The point whose width is scrolled. Scrolling goes on with one undo step.
    pub scrolls: Option<usize>,
}

pub struct Panel {
    pub parts: Parts,
    listen: WidgetId,
    names: Vec<String>,
    /// Frequency, Gain and Width of each point, and then those that show without one.
    dials: Vec<[WidgetId; 3]>,
    level: WidgetId,
    chosen: Option<usize>,
    /// Where the chosen point was last, so that the nearest one can be chosen after it.
    at: [f32; 2],
    /// Someone just tried to add a ninth point.
    full: bool,
    /// Listen is on.
    listening: bool,
}

impl Panel {
    /// Adds the widgets below `card`, and their controls to `shown`.
    pub fn new(
        tree: &mut Tree,
        card: WidgetId,
        device: &DeviceDescriptor,
        shown: &mut Shown,
    ) -> Self {
        let ParameterKind::Choice { names, .. } = &parameter(device, shape(0)).kind else {
            unreachable!("the type of a point is a choice");
        };
        let names: Vec<_> = names.iter().map(ToString::to_string).collect();
        let sentence = tree.add(card, Sentence::new(Vec::new()));
        let listen = tree.add(card, listen_button(false));
        let graph = Graph::new(LABEL, ["", ""]).many(MARKS, HEIGHTS, MIDDLE);
        let picture = tree.add(card, graph);
        let keys = Graph::add_keys(tree, picture, POINTS);
        let choices = names.iter().map(String::as_str);
        let choices: Vec<_> = choices.zip(TYPES.map(|kind| kind.curve)).collect();
        let mut parts = Parts::of_points(tree, card, sentence, (picture, keys), &choices);
        let row = parts.row.expect("this panel has types");
        let mut dials = Vec::new();
        for place in 0..POINTS {
            // Nothing else shows these two, so the row stands for them.
            for id in [on(place), shape(place)] {
                shown
                    .controls
                    .push(Control::new(row, parameter(device, id)));
            }
            let ids = [
                ("Frequency", frequency(place)),
                ("Gain", gain(place)),
                ("Width", width(place)),
            ];
            dials.push(ids.map(|(name, id)| {
                let parameter = parameter(device, id);
                let (cell, control) = Cell::named(tree, card, ID, parameter, name);
                shown.controls.push(control);
                cell.id()
            }));
        }
        let none = ["Frequency", "Gain", "Width"].into_iter();
        let none: Vec<_> = none
            .zip([frequency(0), gain(0), width(0)])
            .map(|(name, id)| {
                let range = dial_range(parameter(device, id)).expect("it is a number");
                let dial = Dial::new(name, range, |_| "–".into(), at_rest(range)).small();
                let id = tree.add(card, dial);
                tree.get_mut::<Dial>(id)
                    .expect("just added")
                    .set_faint(true);
                id
            })
            .collect();
        dials.push([none[0], none[1], none[2]]);
        let (level, control) = Cell::new(tree, card, ID, parameter(device, LEVEL));
        shown.controls.push(control);
        let level = level.id();
        parts.dials = dials[NONE].into_iter().chain([level]).collect();
        Self {
            parts,
            listen,
            names,
            dials,
            level,
            chosen: None,
            at: [0.0, MIDDLE],
            full: false,
            listening: false,
        }
    }

    /// Forgets the effect that had this card.
    pub fn forget(&mut self) {
        (self.chosen, self.full) = (None, false);
    }

    /// The chosen point, counted from 0.
    pub fn chosen(&self) -> Option<usize> {
        self.chosen
    }

    /// Makes Listen blue while it is on. Returns whether that is a change.
    pub fn set_listening(&mut self, tree: &mut Tree, on: bool) -> bool {
        if std::mem::replace(&mut self.listening, on) == on {
            return false;
        }
        let button = tree.get_mut::<Button>(self.listen);
        *button.expect("this widget is a button") = listen_button(on);
        true
    }

    /// What has the keyboard after a change: the chosen point, if there is one.
    pub fn focus(&self) -> Option<WidgetId> {
        self.parts.keys.get(self.chosen?).copied()
    }

    /// Where the keyboard starts.
    pub fn first(&self) -> WidgetId {
        self.focus().unwrap_or(self.level)
    }

    /// Makes everything agree with the sound. The dials are shown with the device's others.
    /// With `travel`, the curve and its points bend to their new places. Returns whether
    /// anything changed.
    pub fn show(
        &mut self,
        tree: &mut Tree,
        shown: &Shown,
        sound: &Sound,
        color: u8,
        travel: bool,
    ) -> bool {
        let points = points_of(shown, sound);
        let places = points.map(|point| point.map(place_in));
        if self.chosen.is_none_or(|chosen| points[chosen].is_none()) {
            let far = |[x, y]: [f32; 2]| (x - self.at[0]).hypot(y - self.at[1]);
            let there = (0..POINTS).filter_map(|i| Some((i, far(places[i]?))));
            self.chosen = there.min_by(|a, b| a.1.total_cmp(&b.1)).map(|(i, _)| i);
        }
        let chosen = self.chosen.and_then(|i| points[i]);
        self.at = chosen.map_or(self.at, place_in);
        self.full &= points.iter().all(Option::is_some);

        let there: Vec<_> = points.iter().flatten().copied().collect();
        let wide = (0..POINTS).filter(|i| points[*i].is_some_and(|p| type_of(p).has_width));
        let spots = places.map(|at| {
            at.map(|at| graph::Point {
                at,
                words: String::new(),
            })
        });
        let graph = tree.get_mut::<Graph>(self.parts.picture);
        let graph = graph.expect("this widget is the picture");
        let (drawing, spots, wide) = (draw(&there), spots.into(), wide.collect());
        let mut changed = if travel {
            let time = fq_ui::TRAVEL;
            graph.travel_many(color, drawing, spots, self.chosen, wide, time)
        } else {
            graph.show_many(color, drawing, spots, self.chosen, wide)
        };

        let place = self.chosen.unwrap_or(NONE);
        let [hertz, db, octaves] = self.dials[place];
        let dials = vec![hertz, db, octaves, self.level];
        changed |= self.parts.dials != dials;
        self.parts.dials = dials;
        let kind = chosen.map(type_of);
        let mut dim = |id, faint| {
            let dial = tree.get_mut::<Dial>(id);
            changed |= dial.expect("this widget is a dial").set_faint(faint);
        };
        dim(db, kind.is_none_or(|kind| !kind.has_gain));
        dim(octaves, kind.is_none_or(|kind| !kind.has_width));
        let like = [frequency(0), gain(0), width(0)].map(|id| shown.parameter(id));
        for (id, like) in self.dials[NONE].into_iter().zip(like) {
            // Nothing is there to be turned.
            let dial = tree.get_mut::<Dial>(id);
            let dial = dial.expect("this widget is a dial");
            changed |= dial.set_value(like.and_then(dial_range).map_or(0.0, at_rest));
        }

        let (names, says, about) = match chosen {
            _ if self.full => (vec![FULL.into()], vec![String::new()], 0),
            None => (vec![EMPTY.into()], vec![String::new()], 0),
            Some(point) => {
                let hertz = shown.parameter(frequency(0));
                let hertz = hertz.map_or_else(String::new, |p| with_unit(p)(point.hertz.into()));
                let types = (0..TYPES.len()).map(|shape| {
                    let shape = shape as f32;
                    says(Point { shape, ..point }, &hertz)
                });
                (self.names.clone(), types.collect(), point.shape as usize)
            }
        };
        let sentence = tree.get_mut::<Sentence>(self.parts.sentence);
        let sentence = sentence.expect("this widget is the sentence");
        changed |= sentence.show_all(names, about, says);
        let marked = chosen.map(|point| point.shape as usize);
        changed |= mark_type(tree, &self.parts.types, marked);
        changed |= dim_types(tree, &self.parts.types, chosen.is_none());
        let side = chosen.map(|_| self.listen);
        changed |= std::mem::replace(&mut self.parts.side, side) != side;
        changed
    }

    /// Does what an action on the panel asks for, or returns `None` if it is about something
    /// else. Show the song afterwards, even if there are no edits. The dials that show a
    /// control are not about this.
    pub fn follow(
        &mut self,
        id: WidgetId,
        action: &Action,
        (tree, shown, sound): (&Tree, &Shown, &Sound),
        device: DeviceId,
    ) -> Option<Followed> {
        let mut followed = Followed::default();
        let key = self.parts.keys.iter().position(|key| *key == id);
        let set = |id, value| shown.set(id, value, device);
        match *action {
            Action::PointAdded(at) if id == self.parts.picture => {
                let edits = self.add(at, shown, sound, device);
                (followed.edits, followed.moves_focus) = (edits, true);
                return Some(followed);
            }
            Action::PointChosen(point) if id == self.parts.picture || key.is_some() => {
                self.chosen = Some(point);
                followed.moves_focus = key.is_none();
            }
            Action::PointAddedBeside(point) if key.is_some() => {
                self.chosen = Some(point);
                return Some(self.add_beside(tree, (shown, sound), device));
            }
            Action::PointReset(point) if id == self.parts.picture || key.is_some() => {
                // The nearest to this one is chosen next.
                self.chosen = Some(point);
                self.at = points_of(shown, sound)[point].map_or(self.at, place_in);
                let ids = [on, shape, frequency, gain, width].map(|control| control(point));
                let usual = ids.into_iter().filter_map(|id| {
                    let value = shown.parameter(id)?.default_value();
                    set(id, value)
                });
                followed.edits = usual.collect();
                followed.moves_focus = true;
            }
            Action::PointMoved(point, [x, y]) if id == self.parts.picture => {
                let now = points_of(shown, sound)[point]?;
                let hertz = (x != place_in(now)[0]).then(|| pictures::hertz_at(x));
                let db = type_of(now).has_gain.then(|| db_at(y));
                let hertz = hertz.and_then(|hertz| set(frequency(point), hertz));
                let db = db.and_then(|db| set(gain(point), db));
                followed.edits = hertz.into_iter().chain(db).collect();
            }
            Action::PointStepped(point, way) if key.is_some() => {
                self.chosen = Some(point);
                let now = points_of(shown, sound)[point]?;
                let (id, steps) = match way {
                    [0, up] if type_of(now).has_gain => (gain(point), up),
                    [0, _] => return Some(followed),
                    [across, _] => (frequency(point), across),
                };
                let range = dial_range(shown.parameter(id)?)?;
                let value = shown.value(sound, id).into();
                let value = range.stepped(value, f64::from(steps) * ARROW);
                followed.edits.extend(set(id, value as f32));
            }
            Action::PointScrolled(point, down) if id == self.parts.picture => {
                let id = width(point);
                let range = dial_range(shown.parameter(id)?)?;
                let value = shown.value(sound, id).into();
                let value = range.stepped(value, -f64::from(down) / SCROLL);
                followed.edits.extend(set(id, value as f32));
                (self.chosen, followed.scrolls) = (Some(point), Some(point));
            }
            Action::Pressed if id == self.listen => followed.listens = true,
            Action::Pressed => {
                let mut types = self.parts.types.iter();
                let kind = types.position(|other| *other == id)?;
                let edit = self.chosen.and_then(|place| set(shape(place), kind as f32));
                followed.edits.extend(edit);
            }
            // They go back to where they were.
            Action::ValueChanged(_) if self.dials[NONE].contains(&id) => {}
            _ => return None,
        }
        self.full = false;
        Some(followed)
    }

    /// Adds a point beside the chosen one, as the menu and + do.
    pub fn add_beside(
        &mut self,
        tree: &Tree,
        (shown, sound): (&Shown, &Sound),
        device: DeviceId,
    ) -> Followed {
        let graph = tree.get::<Graph>(self.parts.picture);
        let beside = graph.and_then(|graph| graph.beside(self.chosen?));
        let at = beside.unwrap_or([pictures::across(FIRST_HERTZ), MIDDLE]);
        Followed {
            edits: self.add(at, shown, sound, device),
            moves_focus: true,
            ..Followed::default()
        }
    }

    /// The edits that add a Bell here, with the lowest number that is free, and choose it.
    fn add(
        &mut self,
        [x, y]: [f32; 2],
        shown: &Shown,
        sound: &Sound,
        id: DeviceId,
    ) -> Vec<Command> {
        let points = points_of(shown, sound);
        let free = points.iter().position(Option::is_none);
        self.full = free.is_none();
        let Some(place) = free else {
            return Vec::new();
        };
        self.chosen = Some(place);
        let usual = |control: ParameterId| {
            let parameter = shown.parameter(control);
            parameter.map_or(0.0, ParameterDescriptor::default_value)
        };
        let values = [
            (on(place), 1.0),
            // A song from elsewhere can have values in a point that is off.
            (shape(place), usual(shape(place))),
            (frequency(place), pictures::hertz_at(x)),
            (gain(place), db_at(y)),
            (width(place), usual(width(place))),
        ];
        let edits = values.into_iter();
        edits
            .filter_map(|(control, value)| shown.set(control, value, id))
            .collect()
    }
}
