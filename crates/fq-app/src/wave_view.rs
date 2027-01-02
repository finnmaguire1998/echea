//! What the Wave tab shows instead of the notes: the chosen clip of sound in full, with its
//! file's name, length and sample rate.
//!
//! It never changes the song. It sends [`Action::ValueChanged`] for a click, with the share
//! of the clip from 0 to 1 that was pointed at, and [`Action::Selected`] with 0 or 1 for the
//! arrows that go back or on by a grid line. To slide the sound inside the clip, it sends
//! [`Action::PointMoved`] after a drag, with the share of the clip that the sound moved to the
//! right, and [`Action::PointStepped`] for Option and an arrow.

use std::ops::Range;

use fq_model::SoundTimes;

use fq_gfx::{Primitive, Rect, Scene, TextLayout, TextSystem};
use fq_ui::{
    accesskit,
    button::Button,
    lanes::{self, View},
    look,
    slider::Slider,
    tree::{
        Action, Event, EventCtx, Handled, Key, LayoutCtx, Modifiers, PaintCtx, Size, Tree, Widget,
        WidgetId,
    },
};

use crate::timeline::{FileState, repeated_edges};

pub const FIND: &str = "Find file…";
pub const NORMALISE: &str = "Normalise";
pub const TALLER: &str = "Taller wave";
/// How much taller the shape is drawn when asked for. It changes no sound.
const TALL: f32 = 4.0;
/// The row with the level and its buttons.
const CONTROLS: f32 = 30.0;
const SLIDER: f32 = 260.0;
const LEAST_SLIDER: f32 = 120.0;
pub const NO_CLIP: &str = "Choose a clip to see its sound.";
const MARGIN: f32 = 12.0;
/// The row with the name, and the room below it.
const INFO: f32 = 28.0;
const GAP: f32 = 16.0;
/// A long name is cut off, but not to less than this.
const LEAST_NAME: f32 = 60.0;
/// Between the button and the shape below it.
const ROOM_UNDER: f32 = 4.0;
const CURSOR: f32 = 1.0;
/// A press that moves less than this is a click.
const SLACK: f32 = 3.0;

/// The clip that is shown.
#[derive(Clone, Debug)]
pub struct Shown {
    pub name: String,
    /// How long it plays, and the file's samples in a second.
    pub seconds: f64,
    pub rate: u32,
    /// Where it starts in the song.
    pub bar: i64,
    pub state: FileState,
    /// Its level in tenths of a decibel.
    pub level: i16,
    /// The first sample that it plays, and how many. Past the end of the file, it plays again.
    pub from: u64,
    pub length: u64,
    /// Where the song's cursor is in it, from 0 to 1.
    pub cursor: Option<f32>,
    pub color: u8,
}

impl Shown {
    fn words(&self) -> [String; 3] {
        let length = if self.seconds < 60.0 {
            format!("{:.1} s", self.seconds)
        } else {
            let whole = self.seconds.round() as u64;
            format!("{}:{:02}", whole / 60, whole % 60)
        };
        let rate = f64::from(self.rate) / 1_000.0;
        [
            length,
            format!("{rate} kHz"),
            format!("Bar {}", self.bar + 1),
        ]
    }

    /// What is said where the shape would be, if there is none.
    fn instead(&self) -> Option<&'static str> {
        match self.state {
            FileState::Reading => Some("Reading…"),
            FileState::Ready(_) => None,
            FileState::Missing => Some("This file is missing, so the clip is silent."),
            FileState::Damaged => Some("This file is damaged, so the clip is silent."),
        }
    }

    fn can_find(&self) -> bool {
        matches!(self.state, FileState::Missing | FileState::Damaged)
    }
}

struct Shaped {
    name: TextLayout,
    about: Vec<TextLayout>,
    instead: Option<TextLayout>,
}

pub struct WaveView {
    /// How wide the button is, or nothing when there is none.
    button: f32,
    shown: Option<Shown>,
    shaped: Option<Shaped>,
    /// Where a press on the shape began, and where it is now.
    press: Option<[f32; 2]>,
    /// Where the shape was last laid out, from the widget's own corner.
    shape_area: Rect,
    /// The shape is drawn taller than it is.
    pub tall: bool,
}

impl Default for WaveView {
    fn default() -> Self {
        Self {
            shown: None,
            shaped: None,
            press: None,
            button: 0.0,
            shape_area: Rect::new(0.0, 0.0, 0.0, 0.0),
            tall: false,
        }
    }
}

impl WaveView {
    /// Adds the view with its controls: the button that finds a file, which starts hidden,
    /// the level, and the buttons that normalise and draw taller.
    pub fn add(tree: &mut Tree, parent: WidgetId) -> [WidgetId; 5] {
        let view = tree.add(parent, Self::default());
        let find = tree.add(view, Button::new(FIND));
        let range = f64::from(SoundTimes::QUIETEST) / 10.0..=f64::from(SoundTimes::LOUDEST) / 10.0;
        let level = tree.add(
            view,
            Slider::new("Level", " dB", range, 0.5, 0.0).one_line(),
        );
        let normalise = tree.add(view, Button::new(NORMALISE).quiet());
        let taller = tree.add(view, Button::new(TALLER).quiet());
        [view, find, level, normalise, taller]
    }

    pub fn show(&mut self, shown: Option<Shown>) {
        self.shown = shown;
        self.shaped = None;
        self.press = None;
    }

    /// How far the sound is being dragged to the right, as a share of the shape.
    fn slid(&self) -> f32 {
        match self.press {
            Some([from, to]) if (to - from).abs() >= SLACK => {
                (to - from) / self.shape_area.w.max(1.0)
            }
            _ => 0.0,
        }
    }

    #[cfg(test)]
    pub fn shown(&self) -> Option<&Shown> {
        self.shown.as_ref()
    }

    fn shape(shown: Option<&Shown>, text: &mut TextSystem) -> Shaped {
        let mut small = |words: &str| text.layout(words, look::SMALL_TEXT, None);
        let Some(shown) = shown else {
            return Shaped {
                name: small(""),
                about: Vec::new(),
                instead: Some(small(NO_CLIP)),
            };
        };
        let about = shown.words().iter().map(|words| small(words)).collect();
        let instead = shown.instead().map(&mut small);
        let name = text.layout(&shown.name, look::STRONG_TEXT, None);
        Shaped {
            name,
            about,
            instead,
        }
    }
}

impl Widget for WaveView {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        ctx.accept_focus();
        ctx.clip_children();
        if self.shaped.is_none() {
            self.shaped = Some(Self::shape(self.shown.as_ref(), ctx.text));
        }
        let [find, level, normalise, taller] = ctx.children()[..] else {
            return max;
        };
        self.button = 0.0;
        if self.shown.as_ref().is_some_and(Shown::can_find) {
            let size = ctx.layout_child(find, Size::new(max.w, INFO - ROOM_UNDER));
            ctx.place_child(find, (max.w - MARGIN - size.w).max(0.0), 0.0);
            self.button = size.w;
        }
        let mut top = INFO;
        if self.shown.is_some() {
            let room = Size::new(max.w, CONTROLS - ROOM_UNDER);
            let normalise_size = ctx.layout_child(normalise, room);
            let taller_size = ctx.layout_child(taller, room);
            let buttons = normalise_size.w + taller_size.w + 2.0 * GAP;
            let wide = (max.w - 2.0 * MARGIN - buttons).clamp(LEAST_SLIDER, SLIDER);
            ctx.layout_child(level, Size::new(wide, CONTROLS - ROOM_UNDER));
            ctx.place_child(level, MARGIN, top);
            let x = MARGIN + wide + GAP;
            ctx.place_child(normalise, x, top);
            ctx.place_child(taller, x + normalise_size.w + GAP, top);
            top += CONTROLS;
        }
        self.shape_area = Rect::new(
            MARGIN,
            top,
            (max.w - 2.0 * MARGIN).max(0.0),
            (max.h - top - MARGIN).max(0.0),
        );
        max
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) -> Handled {
        match *event {
            Event::PointerDown { point: [x, y], .. } if self.shown.is_some() => {
                let area = self.shape_area;
                if !area.contains([x, y]) {
                    return Handled::No;
                }
                ctx.request_focus();
                self.press = Some([x, x]);
            }
            Event::PointerMove { point: [x, _] } => match &mut self.press {
                Some(press) => press[1] = x,
                None => return Handled::No,
            },
            Event::PointerUp { point: [x, _] } => {
                let Some([from, _]) = self.press else {
                    return Handled::No;
                };
                self.press = Some([from, x]);
                let (area, slid) = (self.shape_area, self.slid());
                self.press = None;
                if slid == 0.0 {
                    let share = ((from - area.x) / area.w.max(1.0)).clamp(0.0, 1.0);
                    ctx.emit(Action::ValueChanged(share.into()));
                } else {
                    ctx.emit(Action::PointMoved(0, [slid, 0.0]));
                }
            }
            Event::PointerCancel => self.press = None,
            Event::KeyDown { key, modifiers, .. } if matches!(key, Key::Left | Key::Right) => {
                let option = Modifiers {
                    word: true,
                    ..Modifiers::default()
                };
                let later = key == Key::Right;
                if modifiers == Modifiers::default() {
                    ctx.emit(Action::Selected(usize::from(later)));
                } else if modifiers == option && self.shown.is_some() {
                    ctx.emit(Action::PointStepped(0, [if later { 1 } else { -1 }, 0]));
                } else {
                    return Handled::No;
                }
            }
            _ => return Handled::No,
        }
        ctx.redraw();
        Handled::Yes
    }

    fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        let (theme, whole) = (ctx.theme(), ctx.rect());
        let Some(shaped) = &self.shaped else { return };
        let area = self.shape_area;
        let area = Rect::new(whole.x + area.x, whole.y + area.y, area.w, area.h);
        scene.push_clip(whole);
        // The name takes what the words after it and the button leave, and is cut off there.
        let about: f32 = shaped.about.iter().map(|words| words.width() + GAP).sum();
        let room = (area.w - about - self.button - GAP).max(LEAST_NAME);
        let name = shaped.name.width().min(room);
        let line = |words: &TextLayout| whole.y + (INFO - words.height()) / 2.0;
        scene.push_clip(Rect::new(area.x, whole.y, name, INFO));
        scene.push(Primitive::Text {
            layout: shaped.name.clone(),
            origin: [area.x, line(&shaped.name)],
            color: theme.text(),
        });
        scene.pop_clip();
        let mut x = area.x + name + GAP;
        for words in &shaped.about {
            scene.push(Primitive::Text {
                layout: words.clone(),
                origin: [x, line(words)],
                color: theme.faint_text(),
            });
            x += words.width() + GAP;
        }
        scene.fill(area, look::RADIUS, theme.panel());
        if let Some(words) = &shaped.instead {
            scene.push(Primitive::Text {
                layout: words.clone(),
                origin: [area.x + MARGIN, area.y + MARGIN],
                color: theme.faint_text(),
            });
        }
        if let Some(shown) = &self.shown {
            if let FileState::Ready(overview) = &shown.state {
                // A tick for each sample.
                let length = i64::try_from(shown.length).unwrap_or(i64::MAX).max(1);
                let view = View {
                    area,
                    start: 0.0,
                    scale: f64::from(area.w) / length as f64,
                };
                let times = lanes::Times {
                    start: 0,
                    length,
                    offset: 0,
                    repeat: (0, length),
                };
                // While it is dragged, the sound is drawn where it would be.
                let frames = overview.frames().max(1) as i64;
                let slid = (f64::from(self.slid()) * length as f64).round() as i64;
                let first = (shown.from as i64 - slid).rem_euclid(frames) as u64;
                let gain = SoundTimes {
                    start: 0,
                    from: 0,
                    length: 0,
                    level: shown.level,
                }
                .gain()
                    * if self.tall { TALL } else { 1.0 };
                let edges = |samples: Range<i64>| {
                    let at = |sample: i64| first.saturating_add(sample.max(0) as u64);
                    let edges = repeated_edges(overview, at(samples.start)..at(samples.end));
                    edges.map(|(low, high)| (low * gain, high * gain))
                };
                let color = theme.track(shown.color);
                lanes::paint_wave(times, &view, area, edges, color, scene);
            }
            if let Some(share) = shown.cursor {
                let x = area.x + share * (area.w - CURSOR);
                let line = Rect::new(x, area.y, CURSOR, area.h);
                scene.fill(line, 0.0, theme.faint_text());
            }
        }
        scene.pop_clip();
        if ctx.shows_ring() {
            look::ring(scene, theme, area, look::RADIUS);
        }
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::Group);
        node.set_label("Wave");
    }
}
