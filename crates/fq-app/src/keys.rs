//! The on-screen keys, and which letter plays which note. The widget only says which
//! notes the pointer plays. The studio plays them, and says which keys to light.
//!
//! On a drum track there are six pads instead of a piano.

use fq_devices::drum_kit::PLACES;
use fq_gfx::{Color, Primitive, Rect, Scene, TextLayout};
use fq_model::MIDI_MAX;
use fq_ui::{
    accesskit,
    look::{self, Theme},
    tree::{Event, EventCtx, Handled, LayoutCtx, PaintCtx, PointerShape, Pointing, Size, Widget},
};
use winit::keyboard::KeyCode;

use crate::{pads::LETTERS as LETTER_NAMES, piano_roll, rack::BANK, track_list::shorten};

/// C3, the first key at first.
const FIRST: u8 = 48;
/// The first key in the highest octaves, which end at the highest pitch.
const LAST_FIRST: u8 = 108;
/// How many keys there is room for. The highest octaves have a few less.
const KEYS: u8 = 24;
/// How hard letters and the pointer play until that is changed.
const VELOCITY: u8 = 100;
/// What 5 takes off it and 6 adds.
const TOUCH_STEP: u8 = 20;
/// The room beside the keys for "Touch 127".
const TOUCH_WIDTH: f32 = 68.0;
/// The height of the keys, in points.
pub const HEIGHT: f32 = 96.0;

const WHITE_KEYS: f32 = 14.0;
/// The size of a black key, compared with a white one.
const BLACK_WIDTH: f32 = 0.6;
const BLACK_HEIGHT: f32 = 0.6;
/// Between two white keys.
const GAP: f32 = 2.0;
/// The width of the arrow at either end, which moves the keys by an octave.
pub const ARROW: f32 = 24.0;
const ARROW_GAP: f32 = 4.0;
/// Half the height of the arrow itself.
const ARROW_SIZE: f32 = 5.0;
/// Between a letter and the bottom of its key.
const LETTER_GAP: f32 = 6.0;

/// Each letter that plays a note, by its place on a US keyboard, from C upwards.
const LETTERS: &str = "AWSEDFTGYHUJKOLP;";

/// Which of [`LETTERS`] plays each drum, in the order of [`PLACES`]. They are side by side.
const PADS: [u8; PLACES.len()] = [0, 2, 4, 5, 7, 9];
const PAD_GAP: f32 = 8.0;

/// What a key on the computer's keyboard does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Letter {
    /// Plays the note this many semitones above the first one.
    Note(u8),
    OctaveDown,
    OctaveUp,
    /// Makes the letters and the pointer play more softly.
    Softer,
    Harder,
    /// Only plays a pad of a drum rack, the one at this place from the bottom left.
    Other(u8),
}

impl Letter {
    /// Goes by the key's place on the keyboard and not by what is printed on it.
    pub fn at(place: KeyCode) -> Option<Self> {
        Some(Self::Note(match place {
            KeyCode::KeyA => 0,
            KeyCode::KeyW => 1,
            KeyCode::KeyS => 2,
            KeyCode::KeyE => 3,
            KeyCode::KeyD => 4,
            KeyCode::KeyF => 5,
            KeyCode::KeyT => 6,
            KeyCode::KeyG => 7,
            KeyCode::KeyY => 8,
            KeyCode::KeyH => 9,
            KeyCode::KeyU => 10,
            KeyCode::KeyJ => 11,
            KeyCode::KeyK => 12,
            KeyCode::KeyO => 13,
            KeyCode::KeyL => 14,
            KeyCode::KeyP => 15,
            KeyCode::Semicolon => 16,
            KeyCode::KeyZ => return Some(Self::OctaveDown),
            KeyCode::KeyX => return Some(Self::OctaveUp),
            KeyCode::Digit5 => return Some(Self::Softer),
            KeyCode::Digit6 => return Some(Self::Harder),
            KeyCode::KeyC => return Some(Self::Other(2)),
            KeyCode::KeyV => return Some(Self::Other(3)),
            KeyCode::KeyQ => return Some(Self::Other(8)),
            KeyCode::KeyR => return Some(Self::Other(11)),
            KeyCode::Digit1 => return Some(Self::Other(12)),
            KeyCode::Digit2 => return Some(Self::Other(13)),
            KeyCode::Digit3 => return Some(Self::Other(14)),
            KeyCode::Digit4 => return Some(Self::Other(15)),
            _ => return None,
        }))
    }
}

impl Letter {
    /// The pad of a rack that it plays, from the bottom left. The pads are laid out as
    /// these keys are: Z X C V, A S D F, Q W E R and 1 2 3 4.
    pub fn pad(self) -> Option<u8> {
        Some(match self {
            Self::OctaveDown => 0,
            Self::OctaveUp => 1,
            // A, S, D and F.
            Self::Note(0) => 4,
            Self::Note(2) => 5,
            Self::Note(4) => 6,
            Self::Note(5) => 7,
            // W and E.
            Self::Note(1) => 9,
            Self::Note(3) => 10,
            Self::Note(_) | Self::Softer | Self::Harder => return None,
            Self::Other(pad) => pad,
        })
    }
}

/// The pads of a rack that the keys show.
#[derive(Clone, Debug, PartialEq)]
pub struct RackKeys {
    /// The note of the pad at the bottom left.
    pub first: u8,
    /// What each is called, from the bottom left to the right and up. An empty one has no
    /// name.
    pub names: [Option<String>; BANK as usize],
}

/// Something the pointer did to a key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Press {
    /// It went down on the key with this pitch. This also ends the last one.
    Down(u8),
    Up,
}

pub struct Keys {
    /// The pitch of the first key, which `A` plays.
    first: u8,
    /// The keys that are down, one bit for each pitch.
    lit: u128,
    /// The key under the pointer while its button is down. This is `Some(None)` when
    /// the pointer was dragged off the keys.
    pointed: Option<Option<u8>>,
    /// The arrow under the pointer. `true` is the one that goes up, here and below.
    over: Option<bool>,
    /// The arrow that the pointer pressed, until its button comes up.
    pressed: Option<bool>,
    /// The arrow whose letter is down.
    lettered: Option<bool>,
    presses: Vec<Press>,
    /// How hard to play, once that has been changed. It shows beside the keys from then
    /// on. It is not saved.
    touch: Option<u8>,
    touch_words: Option<TextLayout>,
    /// One for each letter.
    letters: Vec<TextLayout>,
    /// There are pads instead of keys.
    drums: bool,
    /// The pads of a rack, instead of either.
    rack: Option<RackKeys>,
    /// The words of those: its letter and name.
    rack_words: Vec<TextLayout>,
    /// One for each pad.
    names: Vec<TextLayout>,
    /// The name of each C, from the lowest.
    octaves: Vec<TextLayout>,
    /// While one key plays a chord: for each pitch, the chord's name if the key is white,
    /// and whether it often comes next.
    chords: Option<Vec<(Option<String>, bool)>>,
    /// Those names, shaped, for the keys that show now.
    chord_words: Vec<(u8, TextLayout)>,
}

impl Keys {
    pub fn new() -> Self {
        Self {
            first: FIRST,
            lit: 0,
            pointed: None,
            over: None,
            pressed: None,
            lettered: None,
            presses: Vec::new(),
            touch: None,
            touch_words: None,
            letters: Vec::new(),
            drums: false,
            rack: None,
            rack_words: Vec::new(),
            names: Vec::new(),
            octaves: Vec::new(),
            chords: None,
            chord_words: Vec::new(),
        }
    }

    /// Names the chord on each white key, and marks those that often come next. `None`
    /// takes the names off. Returns whether that changed.
    pub fn show_chords(&mut self, chords: Option<Vec<(Option<String>, bool)>>) -> bool {
        if self.chords == chords {
            return false;
        }
        self.chords = chords;
        self.chord_words.clear();
        true
    }

    /// What the key with this pitch is marked with, if anything.
    #[cfg(test)]
    pub fn chord_shown(&self, pitch: u8) -> Option<(&str, bool)> {
        let (name, next) = self.chords.as_ref()?.get(usize::from(pitch))?;
        Some((name.as_deref()?, *next))
    }

    /// How hard letters and the pointer play.
    pub fn velocity(&self) -> u8 {
        self.touch.unwrap_or(VELOCITY)
    }

    /// Plays more softly or harder from now on. Returns whether to draw again.
    pub fn change_touch(&mut self, harder: bool) -> bool {
        let velocity = if harder {
            (self.velocity() + TOUCH_STEP).min(MIDI_MAX)
        } else {
            (self.velocity() - TOUCH_STEP).max(TOUCH_STEP)
        };
        if self.touch.replace(velocity) == Some(velocity) {
            return false;
        }
        self.touch_words = None;
        // A rack's names have less room beside the touch.
        self.rack_words.clear();
        true
    }

    /// The part of `whole` that the keys or pads fill.
    fn body(&self, whole: Rect) -> Rect {
        let beside = self.touch.map_or(0.0, |_| TOUCH_WIDTH);
        Rect::new(whole.x, whole.y, (whole.w - beside).max(0.0), whole.h)
    }

    /// Shows the pads of a drum kit, or a piano.
    pub fn show_drums(&mut self, drums: bool) {
        if self.drums != drums {
            self.let_go();
            (self.over, self.lettered) = (None, None);
            self.drums = drums;
        }
    }

    /// Shows the pads of a rack, or goes back to what the drums or piano show.
    pub fn show_rack(&mut self, rack: Option<RackKeys>) -> bool {
        if self.rack == rack {
            return false;
        }
        if self.rack.is_some() != rack.is_some() {
            self.let_go();
            (self.over, self.lettered) = (None, None);
        }
        self.rack = rack;
        self.rack_words.clear();
        true
    }

    /// The pitch that a letter plays on the pads of a rack. `None` if this is not a rack.
    pub fn rack_pitch(&self, letter: Letter) -> Option<Option<u8>> {
        let rack = self.rack.as_ref()?;
        Some(letter.pad().map(|pad| rack.first + pad))
    }

    /// The pitch that a letter plays now.
    pub fn pitch(&self, semitones: u8) -> Option<u8> {
        if self.drums {
            let pad = PADS.iter().position(|letter| *letter == semitones)?;
            return Some(PLACES[pad].pitch);
        }
        Some(self.first + semitones).filter(|pitch| *pitch <= MIDI_MAX)
    }

    /// Goes back to the octave that they start in.
    pub fn go_home(&mut self) {
        self.first = FIRST;
    }

    /// Moves the keys by an octave, as far as there are pitches. Returns whether they
    /// moved.
    pub fn move_octave(&mut self, up: bool) -> bool {
        if self.drums || self.rack.is_some() {
            return false;
        }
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

    /// The first and last pitch shown.
    pub fn range(&self) -> (u8, u8) {
        (self.first, MIDI_MAX.min(self.first + KEYS - 1))
    }

    fn can_move(&self, up: bool) -> bool {
        self.first != if up { LAST_FIRST } else { 0 }
    }

    /// Every key that is shown. White keys come first, because black ones lie on top.
    fn in_drawing_order(&self) -> impl DoubleEndedIterator<Item = u8> + use<> {
        let (first, last) = self.range();
        let all = first..=last;
        let whites = all.clone().filter(|pitch| !piano_roll::is_black(*pitch));
        whites.chain(all.filter(|pitch| piano_roll::is_black(*pitch)))
    }

    /// The area of one key, where the whole widget covers `whole`.
    fn key_rect(&self, whole: Rect, pitch: u8) -> Rect {
        let side = ARROW + ARROW_GAP;
        let whites_before = (self.first..pitch)
            .filter(|p| !piano_roll::is_black(*p))
            .count() as f32;
        let w = (whole.w - 2.0 * side).max(0.0) / WHITE_KEYS;
        let left = whole.x + side + whites_before * w;
        if piano_roll::is_black(pitch) {
            let narrow = w * BLACK_WIDTH;
            Rect::new(left - narrow / 2.0, whole.y, narrow, whole.h * BLACK_HEIGHT)
        } else {
            Rect::new(left, whole.y, w, whole.h)
        }
    }

    /// The key at a point measured from the top left corner of the widget.
    fn pitch_at(&self, size: Size, point: [f32; 2]) -> Option<u8> {
        let body = self.body(size.area());
        if let Some(rack) = &self.rack {
            let mut places = 0..BANK;
            let under = places.find(|i| rack_rect(body, usize::from(*i)).contains(point));
            return under.map(|i| rack.first + i);
        }
        if self.drums {
            let mut pads = PLACES.iter().zip(0..);
            let under = pads.find(|(_, i)| pad_rect(body, *i).contains(point));
            return under.map(|(place, _)| place.pitch);
        }
        let mut keys = self.in_drawing_order().rev();
        keys.find(|pitch| self.key_rect(body, *pitch).contains(point))
    }

    /// The arrow at a point measured from the top left corner of the widget.
    fn arrow_at(&self, size: Size, point: [f32; 2]) -> Option<bool> {
        let pads = self.drums || self.rack.is_some();
        let mut arrows = [false, true].into_iter().filter(|_| !pads);
        arrows.find(|up| arrow_rect(self.body(size.area()), *up).contains(point))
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

    fn paint_pads(&self, whole: Rect, theme: Theme, scene: &mut Scene) {
        for (i, place) in PLACES.iter().enumerate() {
            let pad = pad_rect(whole, i);
            let lit = self.lit & (1 << place.pitch) != 0;
            let (fill, name_ink, letter_ink) = if lit {
                (theme.accent(), theme.on_accent(), theme.on_accent())
            } else {
                (theme.control(), theme.text(), theme.faint_text())
            };
            scene.fill(pad, look::RADIUS, fill);
            let (Some(name), Some(letter)) =
                (self.names.get(i), self.letters.get(usize::from(PADS[i])))
            else {
                continue;
            };
            let center = |text: &TextLayout| pad.x + (pad.w - text.width()) / 2.0;
            let bottom = pad.y + pad.h - letter.height() - LETTER_GAP;
            for (text, y, color) in [
                (name, pad.y + (pad.h - name.height()) / 2.0, name_ink),
                (letter, bottom, letter_ink),
            ] {
                scene.push(Primitive::Text {
                    layout: text.clone(),
                    origin: [center(text), y],
                    color,
                });
            }
        }
    }

    fn paint_rack(&self, whole: Rect, rack: &RackKeys, theme: Theme, scene: &mut Scene) {
        for (i, (name, words)) in rack.names.iter().zip(&self.rack_words).enumerate() {
            let pad = rack_rect(whole, i);
            let pitch = rack.first + i as u8;
            let (fill, ink) = if self.lit & (1 << pitch) != 0 {
                (theme.accent(), theme.on_accent())
            } else if name.is_some() {
                (theme.control(), theme.text())
            } else {
                (theme.control(), theme.faint_text())
            };
            scene.fill(pad, look::NOTE_RADIUS, fill);
            scene.push(Primitive::Text {
                layout: words.clone(),
                origin: [pad.x + 6.0, pad.y + (pad.h - words.height()) / 2.0],
                color: ink,
            });
        }
    }

    /// Whether the pointer's button went down here and is still down.
    pub fn is_pressed(&self) -> bool {
        self.pointed.is_some()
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

    fn point_at(&mut self, pitch: Option<u8>) {
        let before = self.pointed.replace(pitch).flatten();
        if before == pitch {
            return;
        }
        self.presses.push(match pitch {
            Some(pitch) => Press::Down(pitch),
            None => Press::Up,
        });
    }

    fn let_go(&mut self) {
        self.pressed = None;
        if self.pointed.take().flatten().is_some() {
            self.presses.push(Press::Up);
        }
    }
}

/// The area of a pad. They share the width.
fn pad_rect(whole: Rect, index: usize) -> Rect {
    let step = (whole.w + PAD_GAP) / PLACES.len() as f32;
    let w = (step - PAD_GAP).max(0.0);
    Rect::new(whole.x + index as f32 * step, whole.y, w, whole.h)
}

/// The area of a pad of a rack. Four lines of four, with the first at the bottom left.
fn rack_rect(whole: Rect, index: usize) -> Rect {
    let gap = 2.0;
    let w = (whole.w - 3.0 * gap).max(0.0) / 4.0;
    let h = (whole.h - 3.0 * gap).max(0.0) / 4.0;
    let (column, up) = (index % 4, index / 4);
    Rect::new(
        whole.x + column as f32 * (w + gap),
        whole.y + (3 - up) as f32 * (h + gap),
        w,
        h,
    )
}

/// The area of the arrow at the left or right end.
fn arrow_rect(whole: Rect, up: bool) -> Rect {
    let x = if up { whole.w - ARROW } else { 0.0 };
    Rect::new(whole.x + x, whole.y, ARROW, whole.h)
}

impl Widget for Keys {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        if self.letters.is_empty() {
            self.letters = LETTERS
                .chars()
                .map(|letter| ctx.text.layout(&letter.to_string(), look::TINY_TEXT, None))
                .collect();
            let names = PLACES.iter().map(|place| place.name);
            self.names = names
                .map(|name| ctx.text.layout(name, look::SMALL_TEXT, None))
                .collect();
            self.octaves = (0..=MIDI_MAX)
                .step_by(12)
                .map(|pitch| {
                    let name = piano_roll::name(pitch);
                    ctx.text.layout(&name, look::TINY_TEXT, None)
                })
                .collect();
        }
        if let Some(velocity) = self.touch.filter(|_| self.touch_words.is_none()) {
            let words = format!("Touch {velocity}");
            self.touch_words = Some(ctx.text.layout(&words, look::SMALL_TEXT, None));
        }
        let width = self.body(Rect::new(0.0, 0.0, max.w, 0.0)).w;
        let first = self.chord_words.first().map(|(pitch, _)| *pitch);
        // The keys may have moved by an octave since these were shaped.
        if first != self.chords.as_ref().map(|_| self.first) {
            let (first, last) = self.range();
            let room = ((width - 2.0 * (ARROW + ARROW_GAP)) / WHITE_KEYS - GAP).max(0.0);
            let chords = self.chords.as_ref();
            self.chord_words = chords.map_or_else(Vec::new, |chords| {
                let named = (first..=last).filter_map(|pitch| {
                    let (name, _) = chords.get(usize::from(pitch))?;
                    let name = name.as_deref()?;
                    Some((pitch, shorten(name, look::TINY_TEXT, room, ctx.text).1))
                });
                named.collect()
            });
        }
        if let Some(rack) = self.rack.as_ref().filter(|_| self.rack_words.is_empty()) {
            let width = (width / 4.0 - 12.0).max(0.0);
            self.rack_words = rack
                .names
                .iter()
                .zip(LETTER_NAMES)
                .map(|(name, letter)| {
                    let words = format!("{letter}  {}", name.as_deref().unwrap_or(""));
                    shorten(&words, look::TINY_TEXT, width, ctx.text).1
                })
                .collect();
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
                    self.point_at(self.pitch_at(ctx.size(), point));
                }
            }
            Event::PointerMove { point } => {
                if self.point_at_arrow(ctx.size(), point) {
                    ctx.redraw();
                }
                if self.pointed.is_none() {
                    return Handled::No;
                }
                self.point_at(self.pitch_at(ctx.size(), point));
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
        if let Some(words) = &self.touch_words {
            let space = ctx.rect().w - whole.w;
            scene.push(Primitive::Text {
                layout: words.clone(),
                origin: [
                    whole.x + whole.w + (space - words.width()) / 2.0,
                    whole.y + (whole.h - words.height()) / 2.0,
                ],
                color: theme.text(),
            });
        }
        if let Some(rack) = &self.rack {
            return self.paint_rack(whole, rack, theme, scene);
        }
        if self.drums {
            return self.paint_pads(whole, theme, scene);
        }
        scene.push_clip(whole);
        self.paint_arrow(whole, false, ctx.hovered(), theme, scene);
        self.paint_arrow(whole, true, ctx.hovered(), theme, scene);
        for pitch in self.in_drawing_order() {
            let black = piano_roll::is_black(pitch);
            let mut key = self.key_rect(whole, pitch);
            if !black {
                key.x += GAP / 2.0;
                key.w = (key.w - GAP).max(0.0);
            }
            let lit = self.lit & (1 << pitch) != 0;
            let next = self.chords.as_ref();
            let next =
                next.is_some_and(|chords| chords.get(usize::from(pitch)).is_some_and(|c| c.1));
            let (fill, ink) = match (lit, black) {
                (true, _) => (theme.accent(), theme.on_accent()),
                (false, true) => (theme.black_key(), theme.white_key()),
                (false, false) => (theme.white_key(), theme.black_key()),
            };
            // A key that is lit already stands out.
            let edge = theme.white_key_edge().filter(|_| !lit && !black);
            scene.push(Primitive::Quad {
                rect: key,
                radius: look::NOTE_RADIUS,
                fill,
                border: if edge.is_some() { 1.0 } else { 0.0 },
                border_color: edge.unwrap_or(Color::TRANSPARENT),
            });
            // The chords that often come next have a bar at the top.
            if next {
                let bar = Rect::new(
                    key.x + 3.0,
                    key.y + key.h * BLACK_HEIGHT + 3.0,
                    key.w - 6.0,
                    4.0,
                );
                scene.fill(bar, 2.0, theme.accent());
            }
            let chord = self.chord_words.iter().find(|(named, _)| *named == pitch);
            if let Some((_, name)) = chord {
                let y = key.y + key.h * BLACK_HEIGHT + 10.0;
                scene.push(Primitive::Text {
                    layout: name.clone(),
                    origin: [key.x + (key.w - name.width()) / 2.0, y],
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
                    && chord.is_none()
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

#[cfg(test)]
pub mod tests {
    use fq_gfx::{Color, TextSystem};
    use fq_ui::tree::{Clipboard, Modifiers, Services, Tree};

    use super::*;

    const SIZE: Size = Size::new(1_400.0, 100.0);

    /// For tests that never copy.
    pub struct NoClipboard;

    impl Clipboard for NoClipboard {
        fn read(&mut self) -> Result<Option<String>, String> {
            Ok(None)
        }

        fn write(&mut self, _: &str) -> Result<(), String> {
            Ok(())
        }
    }

    /// The keys in a window of their own.
    struct Shown {
        tree: Tree,
        text: TextSystem,
        size: Size,
    }

    impl Shown {
        fn new(width: f32) -> Self {
            let mut shown = Self {
                tree: Tree::new(Keys::new()),
                text: TextSystem::default(),
                size: Size::new(width, HEIGHT),
            };
            shown.tree.layout(shown.size, &mut shown.text);
            shown
        }

        fn keys(&mut self) -> &mut Keys {
            self.tree.get_mut(self.tree.root()).unwrap()
        }

        /// Returns whether to draw again.
        fn send(&mut self, event: Event) -> bool {
            let mut services = Services {
                text: &mut self.text,
                clipboard: &mut NoClipboard,
            };
            let outcome = self.tree.event(&event, &mut services);
            self.tree.layout(self.size, &mut self.text);
            outcome.redraw
        }

        fn down(&mut self, point: [f32; 2]) -> bool {
            self.send(Event::PointerDown {
                point,
                clicks: 1,
                modifiers: Modifiers::default(),
            })
        }

        fn arrow(&self, up: bool) -> [f32; 2] {
            let area = arrow_rect(self.size.area(), up);
            [area.x + area.w / 2.0, area.y + area.h / 2.0]
        }

        /// The colours of an arrow's button and its triangle.
        fn colors(&self, up: bool) -> (Color, Color) {
            let mut scene = Scene::default();
            self.tree.paint(&mut scene);
            let area = arrow_rect(self.size.area(), up);
            let mut fills = scene.items().filter_map(|(item, _)| match item {
                Primitive::Quad { rect, fill, .. } if *rect == area => Some(*fill),
                _ => None,
            });
            let mut marks = scene.items().filter_map(|(item, _)| match item {
                Primitive::Triangle { corners, color, .. } if area.contains(corners[0]) => {
                    Some(*color)
                }
                _ => None,
            });
            (fills.next().unwrap(), marks.next().unwrap())
        }

        /// Every text and its area.
        fn texts(&self) -> Vec<(TextLayout, Rect)> {
            let mut scene = Scene::default();
            self.tree.paint(&mut scene);
            let texts = scene.items().filter_map(|(item, _)| match item {
                Primitive::Text { layout, origin, .. } => {
                    let [x, y] = *origin;
                    let area = Rect::new(x, y, layout.width(), layout.height());
                    Some((layout.clone(), area))
                }
                _ => None,
            });
            texts.collect()
        }
    }

    fn rest() -> (Color, Color) {
        (Theme::Charcoal.control(), Theme::Charcoal.text())
    }

    fn lit() -> (Color, Color) {
        (Theme::Charcoal.accent(), Theme::Charcoal.on_accent())
    }

    fn stuck() -> (Color, Color) {
        (Theme::Charcoal.control(), Theme::Charcoal.field_edge())
    }

    #[test]
    fn the_touch_shows_beside_the_keys_once_it_has_changed() {
        // The narrowest that the keys are, and a wide window.
        for width in [616.0, 1_256.0] {
            let mut s = Shown::new(width);
            let before = s.texts().len();
            for (harder, level) in [(false, 80), (true, 100), (true, 120), (true, 127)] {
                assert!(s.keys().change_touch(harder));
                s.tree.layout(s.size, &mut s.text);
                assert_eq!(s.keys().velocity(), level);
                let words = format!("Touch {level}");
                let words = s.text.layout(&words, look::SMALL_TEXT, None);
                let texts = s.texts();
                assert_eq!(texts.len(), before + 1);
                let found = texts
                    .iter()
                    .find(|(text, _)| glyphs(text) == glyphs(&words));
                let (_, area) = found.expect("the level is written");
                assert!(area.x + area.w <= width, "nothing is cut off");
                let size = s.size;
                let body = s.keys().body(size.area());
                assert!(area.x >= body.x + body.w, "it is beside the keys");
            }
            assert!(!s.keys().change_touch(true), "it stays at the most");
        }
    }

    #[test]
    fn an_arrow_lights_while_it_is_pressed() {
        for up in [false, true] {
            let mut s = Shown::new(616.0);
            let point = s.arrow(up);
            assert_eq!(s.colors(up), rest());
            let hovered = (Theme::Charcoal.control_hovered(), Theme::Charcoal.text());
            assert!(s.send(Event::PointerMove { point }));
            assert_eq!((s.colors(up), s.colors(!up)), (hovered, rest()));
            assert!(s.down(point));
            assert_eq!((s.colors(up), s.colors(!up)), (lit(), rest()));
            assert!(s.send(Event::PointerUp { point }));
            assert_eq!(s.colors(up), hovered);
            // Off the arrow, but still on the keys.
            assert!(s.send(Event::PointerMove {
                point: [300.0, 90.0]
            }));
            assert_eq!(s.colors(up), rest());
        }
    }

    #[test]
    fn an_arrow_goes_out_wherever_the_press_ends() {
        let mut s = Shown::new(616.0);
        let point = s.arrow(true);
        for outside in [[300.0, 90.0], [-50.0, -50.0], s.arrow(false)] {
            s.down(point);
            assert!(s.send(Event::PointerMove { point: outside }));
            assert_ne!(s.colors(true), lit());
            // As a button does, it lights again if the pointer comes back.
            assert!(s.send(Event::PointerMove { point }));
            assert_eq!(s.colors(true), lit());
            s.send(Event::PointerMove { point: outside });
            s.send(Event::PointerUp { point: outside });
            assert_eq!(s.colors(true), rest());
            assert_ne!(s.colors(false), lit());
            s.keys().move_octave(false);
        }
        s.down(point);
        assert!(s.send(Event::PointerCancel));
        assert_ne!(s.colors(true), lit());
        assert_eq!(s.keys().take_presses(), [], "an arrow plays nothing");
    }

    #[test]
    fn an_arrow_that_can_do_nothing_does_not_light() {
        for up in [false, true] {
            let mut s = Shown::new(616.0);
            let point = s.arrow(up);
            while s.keys().first != if up { LAST_FIRST } else { 0 } {
                s.down(point);
                assert_eq!(s.colors(up), lit(), "also for the last octave");
                s.send(Event::PointerUp { point });
            }
            assert_eq!((s.colors(up), s.colors(!up)), (stuck(), rest()));
            s.down(point);
            assert_eq!(s.colors(up), stuck());
        }
    }

    #[test]
    fn a_letter_lights_its_arrow() {
        let mut s = Shown::new(616.0);
        for up in [false, true] {
            assert!(s.keys().press_arrow(Some(up)));
            assert!(!s.keys().press_arrow(Some(up)));
            assert_eq!((s.colors(up), s.colors(!up)), (lit(), rest()));
        }
        assert!(s.keys().press_arrow(None));
        assert_eq!((s.colors(false), s.colors(true)), (rest(), rest()));
        assert!(!s.keys().press_arrow(None));
        // The pads have no arrows, so none is lit when the piano comes back.
        s.keys().press_arrow(Some(true));
        s.keys().show_drums(true);
        s.keys().show_drums(false);
        assert_eq!(s.colors(true), rest());
    }

    #[test]
    fn every_c_has_its_name() {
        for width in [616.0, 1_256.0] {
            let mut s = Shown::new(width);
            while s.keys().move_octave(false) {}
            for octave in 0..=9 {
                let first = octave * 12;
                assert_eq!(s.keys().range(), (first, (first + 23).min(127)));
                let texts = s.texts();
                // The letters, and then a name on each C.
                assert_eq!(texts.len(), LETTERS.len() + 2, "{first}");
                for pitch in [first, first + 12] {
                    let name = crate::piano_roll::name(pitch);
                    let expected = s.text.layout(&name, look::TINY_TEXT, None);
                    let size = s.size;
                    let key = s.keys().key_rect(size.area(), pitch);
                    let same = |(text, area): &&(TextLayout, Rect)| {
                        key.contains([area.x, area.y]) && glyphs(text) == glyphs(&expected)
                    };
                    let found = texts.iter().find(same);
                    let (_, area) = found.unwrap_or_else(|| panic!("{name}"));
                    assert!(area.x + area.w <= key.x + key.w, "{name} fits");
                    assert!(area.y >= HEIGHT * BLACK_HEIGHT, "nothing covers {name}");
                }
                for (i, (_, a)) in texts.iter().enumerate() {
                    for (_, b) in &texts[..i] {
                        assert!(a.intersect(*b).is_empty(), "{a:?} {b:?}");
                    }
                }
                assert_eq!(s.keys().move_octave(true), octave < 9);
            }
        }
    }

    /// What a text looks like, whatever it was made from.
    fn glyphs(text: &TextLayout) -> String {
        format!("{text:?}")
    }

    #[test]
    fn names_can_be_told_apart() {
        let mut text = TextSystem::default();
        let mut look = |name: &str| glyphs(&text.layout(name, look::TINY_TEXT, None));
        assert_eq!(look("C3"), look("C3"));
        assert_ne!(look("C3"), look("C4"));
    }

    #[test]
    fn letters_are_laid_out_like_a_piano() {
        let white = "ASDFGHJKL;";
        let black = "WETYUOP";
        for (letter, semitones) in LETTERS.chars().zip(0..) {
            let row = if piano_roll::is_black(semitones) {
                black
            } else {
                white
            };
            assert!(row.contains(letter), "{letter}");
        }
        assert_eq!(LETTERS.len(), white.len() + black.len());
        assert_eq!(Letter::at(KeyCode::KeyA), Some(Letter::Note(0)));
        assert_eq!(Letter::at(KeyCode::Semicolon), Some(Letter::Note(16)));
        assert_eq!(Letter::at(KeyCode::KeyZ), Some(Letter::OctaveDown));
        assert_eq!(Letter::at(KeyCode::KeyX), Some(Letter::OctaveUp));
        // These only play the pads of a rack.
        assert_eq!(Letter::at(KeyCode::KeyQ), Some(Letter::Other(8)));
        assert_eq!(Letter::at(KeyCode::KeyN), None);
        assert_eq!(Letter::at(KeyCode::Space), None);
    }

    #[test]
    fn white_keys_are_light_in_every_theme() {
        let mut tree = fq_ui::tree::Tree::new(Keys::new());
        tree.layout(SIZE, &mut TextSystem::default());
        for theme in Theme::ALL {
            tree.set_theme(theme);
            let mut scene = Scene::default();
            tree.paint(&mut scene);
            let count = |color| {
                let fills = scene.items().filter(
                    |(item, _)| matches!(item, Primitive::Quad { fill, .. } if *fill == color),
                );
                fills.count()
            };
            let all = Keys::new().in_drawing_order().count();
            let black = Keys::new()
                .in_drawing_order()
                .filter(|p| piano_roll::is_black(*p))
                .count();
            assert_eq!(count(theme.white_key()), all - black, "{theme:?}");
            assert_eq!(count(theme.black_key()), black, "{theme:?}");
        }
    }

    #[test]
    fn only_light_draws_a_line_around_its_white_keys() {
        let mut keys = Keys::new();
        let mut pitches = keys.in_drawing_order().collect::<Vec<_>>();
        let lit = *pitches.iter().find(|p| !piano_roll::is_black(**p)).unwrap();
        keys.light(1 << lit);
        let mut tree = fq_ui::tree::Tree::new(keys);
        tree.layout(SIZE, &mut TextSystem::default());
        // The arrows are drawn before the keys.
        pitches.splice(0..0, [lit; 2]);
        let mut places = None;
        for theme in Theme::ALL {
            tree.set_theme(theme);
            let mut scene = Scene::default();
            tree.paint(&mut scene);
            let quads = scene.items().filter_map(|(item, _)| match item {
                Primitive::Quad {
                    rect,
                    border,
                    border_color,
                    ..
                } => Some((*rect, *border, *border_color)),
                _ => None,
            });
            let quads = quads.collect::<Vec<_>>();
            assert_eq!(quads.len(), pitches.len());
            for ((_, border, color), pitch) in quads.iter().zip(&pitches) {
                let lined = theme == Theme::Light && *pitch != lit && !piano_roll::is_black(*pitch);
                assert_eq!(*border, f32::from(u8::from(lined)), "{theme:?} {pitch}");
                if lined {
                    assert_eq!(*color, theme.field_edge());
                }
            }
            // No key changes size or place.
            let rects = quads.iter().map(|quad| quad.0).collect::<Vec<_>>();
            assert_eq!(*places.get_or_insert_with(|| rects.clone()), rects);
        }
    }

    #[test]
    fn each_drum_has_a_letter_and_a_pad() {
        let mut keys = Keys::new();
        keys.show_drums(true);
        let played = LETTERS.chars().zip(0..);
        let played = played.filter_map(|(letter, i)| Some((letter, keys.pitch(i)?)));
        let expected = "ASDFGH".chars().zip(PLACES.map(|place| place.pitch));
        assert!(played.eq(expected));
        for width in [616.0, 1_400.0] {
            let size = Size::new(width, HEIGHT);
            for (i, place) in PLACES.iter().enumerate() {
                let pad = pad_rect(size.area(), i);
                let middle = pad.x + pad.w / 2.0;
                assert_eq!(keys.pitch_at(size, [middle, 48.0]), Some(place.pitch));
                assert_eq!(keys.pitch_at(size, [pad.x + pad.w + 1.0, 48.0]), None);
                let name = TextSystem::default().layout(place.name, look::SMALL_TEXT, None);
                assert!(name.width() + 8.0 <= pad.w);
            }
            let last = pad_rect(size.area(), 5);
            assert!((last.x + last.w - width).abs() < 0.01);
        }
        assert!(!keys.move_octave(true), "Z and X do nothing");
        keys.show_drums(false);
        assert_eq!(keys.pitch(0), Some(48), "the piano is where it was");
    }

    #[test]
    fn octaves_cover_every_pitch() {
        let mut keys = Keys::new();
        assert_eq!((keys.pitch(0), keys.pitch(16)), (Some(48), Some(64)));
        for up in [false, true] {
            let mut moves = 0;
            while keys.move_octave(up) {
                moves += 1;
            }
            assert_eq!(moves, if up { 9 } else { 4 });
            assert!(!keys.can_move(up) && keys.can_move(!up));
            let first = if up { 108 } else { 0 };
            let ends = (keys.pitch(0), keys.pitch(16));
            assert_eq!(ends, (Some(first), Some(first + 16)));
            let highest = if up { 127 } else { 23 };
            assert_eq!(keys.in_drawing_order().min(), Some(first));
            assert_eq!(keys.in_drawing_order().max(), Some(highest));
        }
    }

    #[test]
    fn every_key_can_be_pressed() {
        let mut keys = Keys::new();
        while keys.move_octave(false) {}
        loop {
            for pitch in keys.in_drawing_order() {
                let key = keys.key_rect(SIZE.area(), pitch);
                // Near the bottom, where nothing covers a white key.
                let point = [key.x + key.w / 2.0, key.y + key.h - 1.0];
                assert_eq!(keys.pitch_at(SIZE, point), Some(pitch));
            }
            if !keys.move_octave(true) {
                break;
            }
        }
        // Where there are no more pitches.
        assert_eq!(keys.pitch_at(SIZE, [SIZE.w - ARROW - 10.0, 90.0]), None);
        let keys = Keys::new();
        // C3 is cut away at the top right by its black neighbour.
        let c = keys.key_rect(SIZE.area(), 48);
        let right = c.x + c.w - 5.0;
        assert_eq!(keys.pitch_at(SIZE, [right, 10.0]), Some(49));
        assert_eq!(keys.pitch_at(SIZE, [right, 90.0]), Some(48));
        let middle = [c.x + 50.0, 50.0];
        for outside in [
            [-1.0, 50.0],
            [ARROW - 1.0, 50.0],
            [SIZE.w - ARROW + 1.0, 50.0],
            [middle[0], -1.0],
            [middle[0], 100.0],
        ] {
            assert_eq!(keys.pitch_at(SIZE, outside), None);
        }
    }

    #[test]
    fn sliding_plays_one_key_at_a_time() {
        let mut keys = Keys::new();
        for pitch in [Some(48), Some(48), Some(50), None, None, Some(52)] {
            keys.point_at(pitch);
        }
        keys.let_go();
        keys.let_go();
        let expected = [
            Press::Down(48),
            Press::Down(50),
            Press::Up,
            Press::Down(52),
            Press::Up,
        ];
        assert_eq!(keys.take_presses(), expected);
        assert_eq!(keys.take_presses(), []);
    }
}
