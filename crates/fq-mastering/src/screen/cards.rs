//! The four cards below the picture: Equaliser, Compressor, Width and Loudness, in the order
//! of the sound. They never change a song themselves: they say what it should become.

use fq_devices::{compressor, create, equaliser, equaliser_picture as picture, limiter, utility};
use fq_engine::device::{Curve, DeviceDescriptor, ParameterDescriptor, ParameterId, ParameterKind};
use fq_gfx::Rect;
use fq_master::{BANDS, COMPRESSOR, EQUALISER, LIMITER, Song, UTILITY, band_hertz};
use fq_ui::{
    dial::{ARROW, Dial, DialRange},
    graph::{self, Drawing, Graph},
    tree::{Action, LayoutCtx, Size, Tree, WidgetId},
};

use super::widgets::{Check, Dot};

/// How tall the cards are.
pub const HEIGHT: f32 = 252.0;
/// Between the cards, and around them.
pub const GAP: f32 = 8.0;
/// The part of a card with its dot and name.
pub const HEADER: f32 = 32.0;
/// The part at the bottom of a card with its words.
pub const WORDS: f32 = 36.0;
const DIAL: Size = Size { w: 104.0, h: 84.0 };
/// The narrowest that the cards with dials are.
const NARROW: f32 = 132.0;
const WIDE: f32 = 176.0;

pub const TITLES: [&str; 4] = ["Equaliser", "Compressor", "Width", "Loudness"];
const DOTS: [&str; 4] = [
    "Turn the equaliser off or on",
    "Turn the compressor off or on",
    "Turn width off or on",
    "Turn loudness off or on",
];
/// The limiter holding the sound back by more than this, in dB, may spoil it.
pub const SQUASHED: f32 = 6.0;
/// A compressor that turns the sound down by less than this, in dB, changes nothing here.
const EVENS: f32 = 0.05;
/// Wider than this, in %, is very wide.
const VERY_WIDE: f32 = 140.0;
/// How far the song's tone goes above and below the middle, in dB.
const TONE_DB: f32 = 30.0;
/// This song can be this much quieter or louder than the others, in dB.
const BESIDE: [f32; 2] = [-6.0, 3.0];
/// How far to scroll for the whole range of a point's width.
const SCROLL: f64 = 500.0;

/// The words of the cards that change.
#[derive(Clone, Default, PartialEq)]
pub struct Words {
    /// At the right of the Equaliser's name.
    pub equaliser: String,
    pub compressor: String,
    pub width: String,
    pub loudness: String,
}

/// What is known of the song, for the words of the cards and the picture.
#[derive(Clone, Copy, Default)]
pub struct Known {
    /// The furthest that the compressor turned it down, in dB.
    pub evens: Option<f32>,
    /// The trim and Louder together, in dB.
    pub turned: Option<f32>,
    /// The furthest that the limiter turned it down, in dB.
    pub held: f32,
    pub tone: Option<[f32; BANDS]>,
    /// The average tone of the other songs.
    pub others: Option<[f32; BANDS]>,
}

/// What came of an action on the cards.
#[derive(Default)]
pub struct Followed {
    /// The song as it should now be.
    pub song: Option<Song>,
    /// What part of the window the change belongs to. Changes of one drag, and of one turn of
    /// a wheel, have the same, and are undone together.
    pub gesture: Option<(WidgetId, usize)>,
    /// The keyboard should go to this widget.
    pub focus: Option<WidgetId>,
}

pub struct Cards {
    pub dots: [WidgetId; 4],
    pub graph: WidgetId,
    pub keys: Vec<WidgetId>,
    pub starts: WidgetId,
    pub strength: WidgetId,
    pub width: WidgetId,
    pub bass: WidgetId,
    pub this_song: WidgetId,
    pub ceiling: WidgetId,
    /// The point of the equaliser that is chosen.
    chosen: Option<usize>,
    devices: [std::sync::Arc<DeviceDescriptor>; 4],
    pub words: Words,
}

fn descriptor(kind: &str) -> std::sync::Arc<DeviceDescriptor> {
    create(kind).expect("this version has it").descriptor()
}

fn parameter(device: &DeviceDescriptor, id: ParameterId) -> &ParameterDescriptor {
    let mut all = device.parameters.iter();
    all.find(|parameter| parameter.id == id)
        .expect("the device has this control")
}

fn dial_range(parameter: &ParameterDescriptor) -> DialRange {
    let ParameterKind::Number {
        min,
        max,
        default,
        curve,
        ..
    } = parameter.kind
    else {
        unreachable!("it is a number");
    };
    DialRange {
        min: min.into(),
        max: max.into(),
        default: default.into(),
        exponential: curve == Curve::Exponential,
        whole: false,
    }
}

/// With a true minus sign.
fn signed(value: f32) -> String {
    let rounded = (value * 10.0).round() / 10.0 + 0.0;
    format!("{rounded:.1}").replace('-', "−")
}

/// Such as "As the rest" or "+1.5 dB".
fn beside_words(db: f64) -> String {
    let db = db as f32;
    match (db * 10.0).round() as i32 {
        0 => "As the rest".into(),
        1.. => format!("+{} dB", signed(db)),
        _ => format!("{} dB", signed(db)),
    }
}

impl Cards {
    pub fn new(tree: &mut Tree, root: WidgetId) -> Self {
        let devices = fq_master::EFFECTS.map(descriptor);
        let dots = DOTS.map(|about| tree.add(root, Dot::new(about)));
        let graph = Graph::new("Equaliser", ["", ""]).many(
            picture::MARKS,
            picture::HEIGHTS,
            picture::MIDDLE,
        );
        let graph = tree.add(root, graph);
        let keys = Graph::add_keys(tree, graph, equaliser::POINTS);
        let mut dial =
            |name: &str, range: DialRange, show: fn(f64) -> String, about: &'static str| {
                let dial = Dial::new(name, range, show, range.default).small();
                tree.add(root, dial.about(about))
            };
        let of = |place: usize, id| dial_range(parameter(&devices[place], id));
        let starts = dial(
            "Starts at",
            of(COMPRESSOR, compressor::STARTS_AT),
            |db| format!("{} dB", signed(db as f32)),
            "Sound louder than this is turned down.",
        );
        let strength = dial(
            "Strength",
            of(COMPRESSOR, compressor::STRENGTH),
            |ratio| format!("{ratio:.1}:1"),
            "How far the loud parts are turned down.",
        );
        let width = dial(
            "Width",
            of(UTILITY, utility::WIDTH),
            |percent| format!("{percent:.0}%"),
            "How different the left and right are. 100% is as it came.",
        );
        let beside = DialRange {
            min: BESIDE[0].into(),
            max: BESIDE[1].into(),
            default: 0.0,
            exponential: false,
            whole: false,
        };
        let this_song = dial(
            "This song",
            beside,
            beside_words,
            "Louder or quieter than the other songs. A quiet song can stay quiet.",
        );
        let ceiling = dial(
            "Ceiling",
            of(LIMITER, limiter::CEILING),
            |db| format!("{} dB", signed(db as f32)),
            "No peak goes above this.",
        );
        let bass = tree.add(root, Check::new("Bass in middle", false));
        Self {
            dots,
            graph,
            keys,
            starts,
            strength,
            width,
            bass,
            this_song,
            ceiling,
            chosen: None,
            devices,
            words: Words::default(),
        }
    }

    /// Whether the keyboard on this widget is the equaliser's.
    pub fn is_picture(&self, id: WidgetId) -> bool {
        id == self.graph || self.keys.contains(&id)
    }

    /// Nothing is chosen in another song.
    pub fn forget(&mut self) {
        self.chosen = None;
    }

    fn value(&self, song: &Song, place: usize, id: ParameterId) -> f32 {
        let value = song.effects[place].values.get(&id.0).copied();
        value.unwrap_or_else(|| parameter(&self.devices[place], id).default_value())
    }

    fn point(&self, song: &Song, place: usize) -> Option<equaliser::Point> {
        let value = |id| self.value(song, EQUALISER, id);
        (value(equaliser::on(place)) >= 0.5).then(|| equaliser::Point {
            shape: value(equaliser::shape(place)),
            hertz: value(equaliser::frequency(place)),
            gain_db: value(equaliser::gain(place)),
            octaves: value(equaliser::width(place)),
        })
    }

    fn points(&self, song: &Song) -> Vec<Option<equaliser::Point>> {
        (0..equaliser::POINTS)
            .map(|place| self.point(song, place))
            .collect()
    }

    /// Makes the cards agree with the song. Returns whether anything changed.
    pub fn show(&mut self, tree: &mut Tree, song: &Song, known: Known) -> bool {
        let mut changed = false;
        for (place, dot) in self.dots.into_iter().enumerate() {
            if let Some(dot) = tree.get_mut::<Dot>(dot) {
                changed |= std::mem::replace(&mut dot.on, song.effects[place].on)
                    != song.effects[place].on;
            }
        }
        changed |= self.show_picture(tree, song, known);
        let on = |place: usize| song.effects[place].on;
        let dials = [
            (
                self.starts,
                self.value(song, COMPRESSOR, compressor::STARTS_AT),
                on(COMPRESSOR),
            ),
            (
                self.strength,
                self.value(song, COMPRESSOR, compressor::STRENGTH),
                on(COMPRESSOR),
            ),
            (
                self.width,
                self.value(song, UTILITY, utility::WIDTH),
                on(UTILITY),
            ),
            (self.this_song, song.beside_db, on(LIMITER)),
            (
                self.ceiling,
                self.value(song, LIMITER, limiter::CEILING),
                on(LIMITER),
            ),
        ];
        for (id, value, on) in dials {
            if let Some(dial) = tree.get_mut::<Dial>(id) {
                changed |= dial.set_value(value.into()) | dial.set_faint(!on);
            }
        }
        let bass = self.value(song, UTILITY, utility::BASS_IN_MIDDLE) > 0.0;
        if let Some(check) = tree.get_mut::<Check>(self.bass) {
            changed |= std::mem::replace(&mut check.on, bass) != bass;
        }
        let words = self.words_of(song, known);
        changed |= words != self.words;
        self.words = words;
        changed
    }

    fn show_picture(&mut self, tree: &mut Tree, song: &Song, known: Known) -> bool {
        let points = self.points(song);
        if self.chosen.is_some_and(|chosen| points[chosen].is_none()) {
            self.chosen = None;
        }
        let there: Vec<_> = points.iter().flatten().copied().collect();
        let tone = |bands: &[f32; BANDS]| -> Vec<[f32; 2]> {
            (0..BANDS)
                .map(|band| {
                    let x = picture::across(band_hertz(band)).clamp(0.0, 1.0);
                    let y = (0.5 + bands[band] / (2.0 * TONE_DB)).clamp(0.0, 1.0);
                    [x, y]
                })
                .collect()
        };
        let drawing = Drawing::Level(picture::line(&there), picture::MIDDLE);
        let behind = known.tone.as_ref().map(tone).unwrap_or_default();
        let dashed = known.others.as_ref().map(tone).unwrap_or_default();
        let spots = points.iter().map(|point| {
            point.map(|point| graph::Point {
                at: picture::place_of(point),
                words: String::new(),
            })
        });
        let wide = points.iter().enumerate();
        let wide = wide.filter(|(_, point)| {
            // The Bell and the Notch.
            point.is_some_and(|point| point.shape < 1.0 || point.shape >= 5.0)
        });
        let wide = wide.map(|(place, _)| place).collect();
        let chosen = self.chosen;
        let Some(graph) = tree.get_mut::<Graph>(self.graph) else {
            return false;
        };
        let mut changed = graph.show_many(0, drawing, spots.collect(), chosen, wide);
        changed |= graph.show_behind(behind, dashed);
        changed |= graph.set_faint(!song.effects[EQUALISER].on);
        changed
    }

    fn words_of(&self, song: &Song, known: Known) -> Words {
        let equaliser = match self.chosen.and_then(|place| self.point(song, place)) {
            Some(point) => {
                let hertz = if point.hertz >= 999.5 {
                    format!("{:.1} kHz", point.hertz / 1_000.0)
                } else {
                    format!("{:.0} Hz", point.hertz)
                };
                if picture::has_gain(point.shape) {
                    let sign = if point.gain_db > 0.0 { "+" } else { "" };
                    format!("{hertz}, {sign}{} dB", signed(point.gain_db))
                } else {
                    hertz
                }
            }
            None if known.others.is_some() => "Dashed: others".into(),
            None => String::new(),
        };
        let compressor = match known.evens {
            Some(evens) if song.effects[COMPRESSOR].on && evens > EVENS => {
                format!("Evens out by up to {} dB.", signed(evens))
            }
            _ if !song.effects[COMPRESSOR].on => "Changes nothing here.".into(),
            Some(_) => "Changes nothing here.".into(),
            None => String::new(),
        };
        let percent = if song.effects[UTILITY].on {
            self.value(song, UTILITY, utility::WIDTH)
        } else {
            100.0
        };
        let width = if percent > VERY_WIDE {
            "Very wide. Check it on one speaker."
        } else if percent > 100.0 {
            "A little wider than it came."
        } else if percent < 100.0 {
            "Narrower than it came."
        } else {
            "As wide as it came."
        };
        let loudness = match known.turned {
            _ if !song.effects[LIMITER].on => "The loudness is left as it is.".into(),
            None => String::new(),
            Some(_) if known.held > SQUASHED => {
                "This may sound squashed. Try a gentler aim.".into()
            }
            Some(turned) if turned < -0.05 => format!("Turned down by {} dB.", signed(-turned)),
            Some(turned) => format!("Turned up by {} dB.", signed(turned.max(0.0))),
        };
        Words {
            equaliser,
            compressor,
            width: width.into(),
            loudness,
        }
    }

    /// Does what an action on the cards asks for, or returns `None` if it is about something
    /// else. Show the song afterwards, even if it did not change.
    pub fn follow(
        &mut self,
        tree: &Tree,
        id: WidgetId,
        action: &Action,
        song: &Song,
    ) -> Option<Followed> {
        let mut followed = Followed {
            gesture: Some((id, 0)),
            ..Followed::default()
        };
        let mut new = song.clone();
        let key = self.keys.iter().position(|key| *key == id);
        if let Some(place) = self.dots.iter().position(|dot| *dot == id) {
            let Action::Pressed = action else {
                return None;
            };
            new.effects[place].on = !new.effects[place].on;
            followed.gesture = None;
        } else if id == self.bass {
            let Action::Pressed = action else {
                return None;
            };
            let on = self.value(song, UTILITY, utility::BASS_IN_MIDDLE) > 0.0;
            set(&mut new, UTILITY, utility::BASS_IN_MIDDLE, f32::from(!on));
            followed.gesture = None;
        } else if let Action::ValueChanged(value) = *action {
            let value = value as f32;
            if id == self.starts {
                set(&mut new, COMPRESSOR, compressor::STARTS_AT, value);
            } else if id == self.strength {
                set(&mut new, COMPRESSOR, compressor::STRENGTH, value);
            } else if id == self.width {
                set(&mut new, UTILITY, utility::WIDTH, value.round());
            } else if id == self.ceiling {
                set(&mut new, LIMITER, limiter::CEILING, picture::rounded(value));
            } else if id == self.this_song {
                new.beside_db = picture::rounded(value);
            } else {
                return None;
            }
        } else if id == self.graph || key.is_some() {
            followed.gesture = self.follow_picture(tree, id, action, song, &mut new, &mut followed);
        } else {
            return None;
        }
        followed.song = (new != *song).then_some(new);
        Some(followed)
    }

    /// Does what an action on the picture asks for. Returns the gesture that it belongs to.
    fn follow_picture(
        &mut self,
        tree: &Tree,
        id: WidgetId,
        action: &Action,
        song: &Song,
        new: &mut Song,
        followed: &mut Followed,
    ) -> Option<(WidgetId, usize)> {
        let keyboard = self.keys.contains(&id);
        match *action {
            Action::PointAdded(at) => {
                followed.focus = self.add(at, song, new);
                None
            }
            Action::PointAddedBeside(point) => {
                let graph = tree.get::<Graph>(self.graph);
                let at = graph.and_then(|graph| graph.beside(point));
                let at = at.unwrap_or([picture::across(1_000.0), picture::MIDDLE]);
                followed.focus = self.add(at, song, new);
                None
            }
            Action::PointChosen(point) => {
                self.chosen = Some(point);
                followed.focus = (!keyboard).then(|| self.keys[point]);
                None
            }
            Action::PointReset(point) => {
                set(new, EQUALISER, equaliser::on(point), 0.0);
                self.chosen = None;
                followed.focus = Some(self.graph);
                None
            }
            Action::PointMoved(point, [x, y]) => {
                let now = self.point(song, point)?;
                let was = picture::place_of(now);
                self.chosen = Some(point);
                if x != was[0] {
                    set(
                        new,
                        EQUALISER,
                        equaliser::frequency(point),
                        picture::hertz_at(x),
                    );
                }
                if picture::has_gain(now.shape) && y != was[1] {
                    set(new, EQUALISER, equaliser::gain(point), picture::db_at(y));
                }
                Some((self.graph, point))
            }
            Action::PointStepped(point, way) => {
                self.chosen = Some(point);
                let now = self.point(song, point)?;
                let (control, steps) = match way {
                    [0, up] if picture::has_gain(now.shape) => (equaliser::gain(point), up),
                    [0, _] => return None,
                    [across, _] => (equaliser::frequency(point), across),
                };
                self.step(song, new, control, f64::from(steps) * ARROW);
                Some((id, point))
            }
            Action::PointScrolled(point, down) => {
                self.chosen = Some(point);
                let control = equaliser::width(point);
                self.step(song, new, control, -f64::from(down) / SCROLL);
                Some((self.graph, point + equaliser::POINTS))
            }
            _ => None,
        }
    }

    /// Turns a control of the equaliser by this share of its range.
    fn step(&self, song: &Song, new: &mut Song, control: ParameterId, share: f64) {
        let range = dial_range(parameter(&self.devices[EQUALISER], control));
        let value = f64::from(self.value(song, EQUALISER, control));
        set(new, EQUALISER, control, range.stepped(value, share) as f32);
    }

    /// Adds a Bell here, with the lowest number that is free, and chooses it. Returns what
    /// has the keyboard then.
    fn add(&mut self, [x, y]: [f32; 2], song: &Song, new: &mut Song) -> Option<WidgetId> {
        let place = (0..equaliser::POINTS).find(|place| self.point(song, *place).is_none())?;
        let usual = |control| parameter(&self.devices[EQUALISER], control).default_value();
        let values = [
            (equaliser::on(place), 1.0),
            // A Bell, whatever a point that was here before was.
            (equaliser::shape(place), 0.0),
            (equaliser::frequency(place), picture::hertz_at(x)),
            (equaliser::gain(place), picture::db_at(y)),
            (equaliser::width(place), usual(equaliser::width(place))),
        ];
        for (control, value) in values {
            set(new, EQUALISER, control, value);
        }
        self.chosen = Some(place);
        Some(self.keys[place])
    }

    /// Places the widgets in `area`, and returns where each card is.
    pub fn place(&self, ctx: &mut LayoutCtx, area: Rect) -> [Rect; 4] {
        let cards = spread(area);
        for (dot, card) in self.dots.into_iter().zip(cards) {
            let size = ctx.layout_child(dot, Size::new(HEADER, HEADER));
            ctx.place_child(dot, card.x + 4.0, card.y + (HEADER - size.h) / 2.0);
        }
        let [eq, compressor, width, loudness] = cards;
        let room = Size::new(eq.w - 2.0 * GAP, eq.h - HEADER - GAP);
        ctx.layout_child(self.graph, room);
        ctx.place_child(self.graph, eq.x + GAP, eq.y + HEADER);
        let mut dial = |id, card: Rect, row: f32| {
            let size = ctx.layout_child(id, DIAL);
            let x = card.x + ((card.w - size.w) / 2.0).round();
            ctx.place_child(id, x, card.y + HEADER + row * DIAL.h);
        };
        dial(self.starts, compressor, 0.0);
        dial(self.strength, compressor, 1.0);
        dial(self.width, width, 0.0);
        dial(self.this_song, loudness, 0.0);
        dial(self.ceiling, loudness, 1.0);
        let size = ctx.layout_child(self.bass, Size::new(width.w, DIAL.h));
        let x = width.x + ((width.w - size.w) / 2.0).round();
        ctx.place_child(self.bass, x, width.y + HEADER + DIAL.h + GAP);
        cards
    }
}

fn set(song: &mut Song, place: usize, id: ParameterId, value: f32) {
    song.effects[place].values.insert(id.0, value);
}

/// Where the four cards are: the equaliser gets what the others leave.
fn spread(area: Rect) -> [Rect; 4] {
    let inner = area.w - 2.0 * GAP;
    let narrow = ((inner - 3.0 * GAP) * 0.18).clamp(NARROW, WIDE).round();
    let first = (inner - 3.0 * (narrow + GAP)).max(0.0);
    let mut x = area.x + GAP;
    [first, narrow, narrow, narrow].map(|w| {
        let card = Rect::new(x, area.y, w, area.h);
        x += w + GAP;
        card
    })
}
