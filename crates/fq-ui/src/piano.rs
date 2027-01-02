//! The on-screen piano: two octaves of keys, with an arrow at each end that moves them by
//! an octave.
//!
//! It only says which notes the pointer plays. The program plays them, and says which keys
//! to light.

use fq_gfx::{Color, Primitive, Rect, Scene, TextLayout};

use crate::{
    look::{self, Theme},
    tree::{Event, EventCtx, Handled, LayoutCtx, PaintCtx, PointerShape, Pointing, Size, Widget},
};

/// How loud a click is at the top of a key or pad, and at the bottom.
const SOFTEST: u8 = 40;
const LOUDEST: u8 = 120;
/// How strongly the softest click lights a key, where 1 is fully.
const FAINTEST: f32 = 0.4;

/// How loud a click is at this height, on a key or pad that covers `key`. Low is loud,
/// because that is where a finger has the most force on a real key.
pub fn click_loudness(key: Rect, y: f32) -> u8 {
    let down = ((y - key.y) / key.h.max(1.0)).clamp(0.0, 1.0);
    SOFTEST + (down * f32::from(LOUDEST - SOFTEST)).round() as u8
}

/// The highest pitch there is.
const HIGHEST: u8 = 127;
/// C3, the first key at first.
const FIRST: u8 = 48;
/// The first key in the highest octaves, which end at the highest pitch.
pub const LAST_FIRST: u8 = 108;
/// How many keys there is room for. The highest octaves have a few less.
const KEYS: u8 = 24;
/// The height of the keys, in points.
pub const HEIGHT: f32 = 96.0;

const WHITE_KEYS: f32 = 14.0;
/// The size of a black key, compared with a white one.
const BLACK_WIDTH: f32 = 0.6;
pub const BLACK_HEIGHT: f32 = 0.6;
/// Between two white keys.
const GAP: f32 = 2.0;
/// The width of the arrow at either end, which moves the keys by an octave.
pub const ARROW: f32 = 24.0;
const ARROW_GAP: f32 = 4.0;
/// Half the height of the arrow itself.
const ARROW_SIZE: f32 = 5.0;
/// Between a letter and the bottom of its key.
pub const LETTER_GAP: f32 = 6.0;

/// Each letter that plays a note, by its place on a US keyboard, from C upwards.
pub const LETTERS: &str = "AWSEDFTGYHUJKOLP;";

/// Whether this pitch is a black key.
pub fn is_black(pitch: u8) -> bool {
    matches!(pitch % 12, 1 | 3 | 6 | 8 | 10)
}

/// A pitch's name, where C4 is middle C.
pub fn name(pitch: u8) -> String {
    const NAMES: [&str; 12] = [
        "C", "C♯", "D", "D♯", "E", "F", "F♯", "G", "G♯", "A", "A♯", "B",
    ];
    let octave = i32::from(pitch / 12) - 1;
    format!("{}{octave}", NAMES[usize::from(pitch % 12)])
}

/// What is written on one pitch's key, if anything, and whether the key is marked.
pub type Mark = (Option<String>, bool);

/// Something the pointer did to a key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Press {
    /// It went down on the key with this pitch. This also ends the last one. `loudness`
    /// is `None` if every click is to be as loud.
    Down {
        pitch: u8,
        loudness: Option<u8>,
    },
    Up,
}

/// The area of the arrow at the left or right end of keys that cover `whole`.
pub fn arrow_rect(whole: Rect, up: bool) -> Rect {
    let x = if up { whole.w - ARROW } else { 0.0 };
    Rect::new(whole.x + x, whole.y, ARROW, whole.h)
}

pub struct Piano {
    /// The pitch of the first key, which `A` plays.
    first: u8,
    /// The keys that are down, one bit for each pitch.
    lit: u128,
    /// The key under the pointer while its button is down. This is `Some(None)` when
    /// the pointer was dragged off the keys.
    pointed: Option<Option<u8>>,
    /// Whether a click is louder the lower it is on a key.
    by_place: bool,
    /// How loud the pointer's press is, if it goes by where it is.
    heard: Option<u8>,
    /// The arrow under the pointer. `true` is the one that goes up, here and below.
    over: Option<bool>,
    /// The arrow that the pointer pressed, until its button comes up.
    pressed: Option<bool>,
    /// The arrow whose letter is down.
    lettered: Option<bool>,
    presses: Vec<Press>,
    /// Width left empty at the right, for something that the program draws there.
    beside: f32,
    /// One for each letter.
    letters: Vec<TextLayout>,
    /// The name of each C, from the lowest.
    octaves: Vec<TextLayout>,
    /// One for each pitch from 0, while the program writes on the keys.
    marks: Option<Vec<Mark>>,
    /// The words of the marks on the keys that show now.
    words: Vec<(u8, TextLayout)>,
    /// The first key when those were shaped.
    shaped_from: Option<u8>,
}

impl Default for Piano {
    fn default() -> Self {
        Self::new()
    }
}

impl Piano {
    pub fn new() -> Self {
        Self {
            first: FIRST,
            lit: 0,
            pointed: None,
            by_place: true,
            heard: None,
            over: None,
            pressed: None,
            lettered: None,
            presses: Vec::new(),
            beside: 0.0,
            letters: Vec::new(),
            octaves: Vec::new(),
            marks: None,
            words: Vec::new(),
            shaped_from: None,
        }
    }

    /// The pitch that the letter this many semitones above the first key plays.
    pub fn pitch(&self, semitones: u8) -> Option<u8> {
        Some(self.first + semitones).filter(|pitch| *pitch <= HIGHEST)
    }

    /// The words on the key of the letter at this place in [`LETTERS`], as of the last
    /// layout.
    pub fn letter(&self, place: usize) -> Option<&TextLayout> {
        self.letters.get(place)
    }

    /// Writes on the keys and marks some, by pitch. `None` takes it off. Returns whether
    /// that changed.
    pub fn set_marks(&mut self, marks: Option<Vec<Mark>>) -> bool {
        if self.marks == marks {
            return false;
        }
        self.marks = marks;
        self.shaped_from = None;
        self.words.clear();
        true
    }

    /// What is on the key with this pitch.
    pub fn mark(&self, pitch: u8) -> Option<&Mark> {
        self.marks.as_ref()?.get(usize::from(pitch))
    }

    /// Goes back to the octave that they start in.
    pub fn go_home(&mut self) {
        self.first = FIRST;
    }

    /// Moves the keys by an octave, as far as there are pitches. Returns whether they
    /// moved.
    pub fn move_octave(&mut self, up: bool) -> bool {
        let first = if up {
            (self.first + 12).min(LAST_FIRST)
        } else {
            self.first.saturating_sub(12)
        };
        std::mem::replace(&mut self.first, first) != first
    }

    /// Lights an arrow while its letter is down. `None` when it comes up. Returns
    /// whether it changed.
    pub fn press_arrow(&mut self, up: Option<bool>) -> bool {
        std::mem::replace(&mut self.lettered, up) != up
    }

    /// Puts out both arrows.
    pub fn forget_arrows(&mut self) {
        (self.over, self.lettered) = (None, None);
    }

    /// Leaves this much width empty at the right, for something that the program draws.
    pub fn leave_beside(&mut self, width: f32) {
        self.beside = width;
    }

    /// The part of `whole` that the keys fill.
    pub fn body(&self, whole: Rect) -> Rect {
        Rect::new(whole.x, whole.y, (whole.w - self.beside).max(0.0), whole.h)
    }

    /// The first and last pitch shown.
    pub fn range(&self) -> (u8, u8) {
        (self.first, HIGHEST.min(self.first + KEYS - 1))
    }

    /// Whether there is another octave that way.
    pub fn can_move(&self, up: bool) -> bool {
        self.first != if up { LAST_FIRST } else { 0 }
    }

    /// Every key that is shown. White keys come first, because black ones lie on top.
    pub fn in_drawing_order(&self) -> impl DoubleEndedIterator<Item = u8> + use<> {
        let (first, last) = self.range();
        let all = first..=last;
        let whites = all.clone().filter(|pitch| !is_black(*pitch));
        whites.chain(all.filter(|pitch| is_black(*pitch)))
    }

    /// The area of one key, where the whole widget covers `whole`.
    pub fn key_rect(&self, whole: Rect, pitch: u8) -> Rect {
        let side = ARROW + ARROW_GAP;
        let whites_before = (self.first..pitch).filter(|p| !is_black(*p)).count() as f32;
        let w = (whole.w - 2.0 * side).max(0.0) / WHITE_KEYS;
        let left = whole.x + side + whites_before * w;
        if is_black(pitch) {
            let narrow = w * BLACK_WIDTH;
            Rect::new(left - narrow / 2.0, whole.y, narrow, whole.h * BLACK_HEIGHT)
        } else {
            Rect::new(left, whole.y, w, whole.h)
        }
    }

    /// The key at a point measured from the top left corner of the widget.
    pub fn pitch_at(&self, size: Size, point: [f32; 2]) -> Option<u8> {
        let mut keys = self.in_drawing_order().rev();
        let body = self.body(size.area());
        keys.find(|pitch| self.key_rect(body, *pitch).contains(point))
    }

    /// The key at a point and its area, both measured from the top left corner of the
    /// widget.
    fn key_under(&self, size: Size, point: [f32; 2]) -> Option<(u8, Rect)> {
        let body = self.body(size.area());
        let pitch = self.pitch_at(size, point)?;
        Some((pitch, self.key_rect(body, pitch)))
    }

    /// The arrow at a point measured from the top left corner of the widget.
    fn arrow_at(&self, size: Size, point: [f32; 2]) -> Option<bool> {
        let mut arrows = [false, true].into_iter();
        let body = self.body(size.area());
        arrows.find(|up| arrow_rect(body, *up).contains(point))
    }

    /// Follows which arrow the pointer is over. Returns whether that changed.
    fn point_at_arrow(&mut self, size: Size, point: [f32; 2]) -> bool {
        let over = self.arrow_at(size, point);
        std::mem::replace(&mut self.over, over) != over
    }

    fn paint_arrow(&self, whole: Rect, up: bool, hovered: bool, theme: Theme, scene: &mut Scene) {
        let area = arrow_rect(whole, up);
        let over = self.over == Some(up);
        // Lit even if this press reached the last octave, because it did something.
        let lit = self.lettered == Some(up) || self.pressed == Some(up) && over;
        let (fill, color) = if lit {
            (theme.accent(), theme.on_accent())
        } else if !self.can_move(up) {
            (theme.control(), theme.field_edge())
        } else if hovered && over && self.pressed.is_none() {
            (theme.control_hovered(), theme.text())
        } else {
            (theme.control(), theme.text())
        };
        scene.fill(area, look::NOTE_RADIUS, fill);
        let [x, y] = [area.x + area.w / 2.0, area.y + area.h / 2.0];
        let tip = if up { ARROW_SIZE } else { -ARROW_SIZE } * 0.6;
        scene.push(Primitive::Triangle {
            corners: [
                [x - tip, y - ARROW_SIZE],
                [x - tip, y + ARROW_SIZE],
                [x + tip, y],
            ],
            rounding: 1.0,
            color,
        });
    }

    /// Whether the pointer's button went down on a key or pad and is still down.
    pub fn is_pressed(&self) -> bool {
        self.pointed.is_some()
    }

    /// The keys that are lit, one bit for each pitch.
    pub fn lit(&self) -> u128 {
        self.lit
    }

    /// Lights the keys that are down, one bit for each pitch. Returns whether it
    /// changed.
    pub fn light(&mut self, pitches: u128) -> bool {
        std::mem::replace(&mut self.lit, pitches) != pitches
    }

    /// Takes what the pointer did since the last call, in order.
    pub fn take_presses(&mut self) -> Vec<Press> {
        std::mem::take(&mut self.presses)
    }

    /// Whether a click is louder the lower it is on a key.
    pub fn goes_by_place(&self) -> bool {
        self.by_place
    }

    /// Makes a click louder the lower it is, or every click alike.
    pub fn go_by_place(&mut self, by_place: bool) {
        self.by_place = by_place;
    }

    /// How loud the key or pad under the pointer was pressed, if that goes by the place.
    pub fn heard(&self) -> Option<u8> {
        self.heard
    }

    /// How strongly this key or pad is lit, from 0 to 1, if it is lit.
    pub fn strength(&self, pitch: u8) -> f32 {
        match self.heard {
            Some(loudness) if self.pointed == Some(Some(pitch)) => {
                let up = f32::from(loudness - SOFTEST) / f32::from(LOUDEST - SOFTEST);
                FAINTEST + (1.0 - FAINTEST) * up
            }
            _ => 1.0,
        }
    }

    /// Follows the pointer to the key or pad under it, or to none, while its button is
    /// down. `under` is its pitch and area, and `y` the pointer's height there. Something
    /// else that is drawn in place of the keys can use this too.
    pub fn point_at(&mut self, under: Option<(u8, Rect)>, y: f32) {
        let pitch = under.map(|(pitch, _)| pitch);
        let before = self.pointed.replace(pitch).flatten();
        if before == pitch {
            return;
        }
        let by_place = self.by_place;
        self.heard = under
            .filter(|_| by_place)
            .map(|(_, key)| click_loudness(key, y));
        let loudness = self.heard;
        self.presses.push(match pitch {
            Some(pitch) => Press::Down { pitch, loudness },
            None => Press::Up,
        });
    }

    /// The pointer's button came up.
    pub fn let_go(&mut self) {
        self.pressed = None;
        self.heard = None;
        if self.pointed.take().flatten().is_some() {
            self.presses.push(Press::Up);
        }
    }
}

impl Widget for Piano {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        if self.letters.is_empty() {
            self.letters = LETTERS
                .chars()
                .map(|letter| ctx.text.layout(&letter.to_string(), look::TINY_TEXT, None))
                .collect();
            self.octaves = (0..=HIGHEST)
                .step_by(12)
                .map(|pitch| ctx.text.layout(&name(pitch), look::TINY_TEXT, None))
                .collect();
        }
        // The keys may have moved by an octave since the words were shaped.
        if self.marks.is_some() && self.shaped_from != Some(self.first) {
            self.shaped_from = Some(self.first);
            let (first, last) = self.range();
            let words = (first..=last).filter_map(|pitch| {
                let word = self.mark(pitch)?.0.as_deref()?;
                Some((pitch, ctx.text.layout(word, look::TINY_TEXT, None)))
            });
            self.words = words.collect();
        }
        Size::new(max.w, HEIGHT.min(max.h))
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) -> Handled {
        match *event {
            Event::PointerDown { point, .. } => {
                self.point_at_arrow(ctx.size(), point);
                if let Some(up) = self.over {
                    if self.move_octave(up) {
                        self.pressed = Some(up);
                        ctx.redraw();
                    }
                } else {
                    self.point_at(self.key_under(ctx.size(), point), point[1]);
                }
            }
            Event::PointerMove { point } => {
                if self.point_at_arrow(ctx.size(), point) {
                    ctx.redraw();
                }
                if self.pointed.is_none() {
                    return Handled::No;
                }
                self.point_at(self.key_under(ctx.size(), point), point[1]);
            }
            Event::PointerUp { .. } | Event::PointerCancel => {
                if self.pressed.is_some() {
                    ctx.redraw();
                }
                self.let_go();
            }
            _ => return Handled::No,
        }
        Handled::Yes
    }

    fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        let theme = ctx.theme();
        let whole = self.body(ctx.rect());
        scene.push_clip(whole);
        self.paint_arrow(whole, false, ctx.hovered(), theme, scene);
        self.paint_arrow(whole, true, ctx.hovered(), theme, scene);
        for pitch in self.in_drawing_order() {
            let black = is_black(pitch);
            let mut key = self.key_rect(whole, pitch);
            if !black {
                key.x += GAP / 2.0;
                key.w = (key.w - GAP).max(0.0);
            }
            let lit = self.lit & (1 << pitch) != 0;
            let (mut fill, mut ink) = if black {
                (theme.black_key(), theme.white_key())
            } else {
                (theme.white_key(), theme.black_key())
            };
            if lit {
                let strength = self.strength(pitch);
                fill = fill.mix(theme.accent(), strength);
                // A faint light leaves the key's own colour for the letter to stand on.
                if strength >= 0.7 {
                    ink = theme.on_accent();
                }
            }
            // A key that is lit already stands out.
            let edge = theme.white_key_edge().filter(|_| !lit && !black);
            scene.push(Primitive::Quad {
                rect: key,
                radius: look::NOTE_RADIUS,
                fill,
                border: if edge.is_some() { 1.0 } else { 0.0 },
                border_color: edge.unwrap_or(Color::TRANSPARENT),
            });
            // A marked key has a bar below where the black keys end.
            let below_black = key.y + key.h * BLACK_HEIGHT;
            if self.mark(pitch).is_some_and(|mark| mark.1) {
                let bar = Rect::new(key.x + 3.0, below_black + 3.0, key.w - 6.0, 4.0);
                scene.fill(bar, 2.0, theme.accent());
            }
            let word = self.words.iter().find(|(named, _)| *named == pitch);
            if let Some((_, word)) = word {
                scene.push(Primitive::Text {
                    layout: word.clone(),
                    origin: [key.x + (key.w - word.width()) / 2.0, below_black + 10.0],
                    color: ink,
                });
            }
            let letter = pitch.checked_sub(self.first);
            if let Some(letter) = letter.and_then(|i| self.letters.get(usize::from(i))) {
                let x = key.x + (key.w - letter.width()) / 2.0;
                let y = key.y + key.h - letter.height() - LETTER_GAP;
                scene.push(Primitive::Text {
                    layout: letter.clone(),
                    origin: [x, y],
                    color: ink,
                });
                // Every C that is shown has a letter.
                if pitch % 12 == 0
                    && word.is_none()
                    && let Some(name) = self.octaves.get(usize::from(pitch / 12))
                {
                    scene.push(Primitive::Text {
                        layout: name.clone(),
                        origin: [key.x + (key.w - name.width()) / 2.0, y - name.height()],
                        color: ink,
                    });
                }
            }
        }
        scene.pop_clip();
    }

    fn pointer_shape(&self, at: Pointing) -> PointerShape {
        if self.pressed.is_some() || self.pointed.is_some() {
            return PointerShape::Hand;
        }
        let usable = match self.arrow_at(at.size, at.point) {
            Some(up) => self.can_move(up),
            None => self.pitch_at(at.size, at.point).is_some(),
        };
        if usable {
            PointerShape::Hand
        } else {
            PointerShape::Usual
        }
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::Group);
        node.set_label("Keys");
    }
}
