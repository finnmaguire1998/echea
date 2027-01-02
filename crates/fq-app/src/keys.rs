//! The on-screen keys, and which letter plays which note. The widget only says which
//! notes the pointer plays. The studio plays them, and says which keys to light.
//!
//! On a drum track there are six pads instead of the piano of `fq_ui::piano`.

use fq_devices::drum_kit::PLACES;
use fq_gfx::{Primitive, Rect, Scene, TextLayout};
use fq_model::MIDI_MAX;
use fq_ui::{
    accesskit,
    look::{self, Theme},
    piano::{LETTER_GAP, Mark, Piano},
    tree::{Event, EventCtx, Handled, LayoutCtx, PaintCtx, PointerShape, Pointing, Size, Widget},
};
use winit::keyboard::KeyCode;

#[cfg(test)]
use fq_ui::piano::HEIGHT;
pub use fq_ui::piano::Press;

use crate::{pads::LETTERS as LETTER_NAMES, rack::BANK, track_list::shorten};

/// How hard letters and the pointer play until that is changed.
const VELOCITY: u8 = 100;
/// What 5 takes off it and 6 adds.
const TOUCH_STEP: u8 = 20;
/// The room beside the keys for "Touch 127".
const TOUCH_WIDTH: f32 = 68.0;

/// Which of [`fq_ui::piano::LETTERS`] plays each drum, in the order of [`PLACES`]. They are side by side.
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

pub struct Keys {
    /// Also follows the pointer, and holds what is lit, for the pads.
    piano: Piano,
    /// How hard to play, once that has been changed. It shows beside the keys from then
    /// on. It is not saved.
    touch: Option<u8>,
    touch_words: Option<TextLayout>,
    /// There are pads instead of keys.
    drums: bool,
    /// The pads of a rack, instead of either.
    rack: Option<RackKeys>,
    /// The words of those: its letter and name.
    rack_words: Vec<TextLayout>,
    /// One for each pad.
    names: Vec<TextLayout>,
}

impl Keys {
    pub fn new() -> Self {
        Self {
            piano: Piano::new(),
            touch: None,
            touch_words: None,
            drums: false,
            rack: None,
            rack_words: Vec::new(),
            names: Vec::new(),
        }
    }

    /// Names the chord on each white key, and marks those that often come next. `None`
    /// takes the names off. Returns whether that changed.
    pub fn show_chords(&mut self, chords: Option<Vec<Mark>>) -> bool {
        self.piano.set_marks(chords)
    }

    /// What the key with this pitch is marked with, if anything.
    #[cfg(test)]
    pub fn chord_shown(&self, pitch: u8) -> Option<(&str, bool)> {
        let (name, next) = self.piano.mark(pitch)?;
        Some((name.as_deref()?, *next))
    }

    /// How hard letters and the pointer play.
    pub fn velocity(&self) -> u8 {
        self.touch.unwrap_or(VELOCITY)
    }

    /// Whether a click is louder the lower it is on a key or pad.
    pub fn goes_by_place(&self) -> bool {
        self.piano.goes_by_place()
    }

    /// Makes a click louder the lower it is, or every click as loud as the letters.
    pub fn go_by_place(&mut self, by_place: bool) {
        self.piano.go_by_place(by_place);
    }

    /// How loud the key or pad under the pointer was pressed, if that goes by the place.
    pub fn heard(&self) -> Option<u8> {
        self.piano.heard()
    }

    /// How strongly this key or pad is lit, from 0 to 1, if it is lit.
    #[cfg(test)]
    pub fn strength(&self, pitch: u8) -> f32 {
        self.piano.strength(pitch)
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
        self.piano.leave_beside(TOUCH_WIDTH);
        // A rack's names have less room beside the touch.
        self.rack_words.clear();
        true
    }

    /// The part of `whole` that the keys or pads fill.
    pub fn body(&self, whole: Rect) -> Rect {
        self.piano.body(whole)
    }

    /// Shows the pads of a drum kit, or a piano.
    pub fn show_drums(&mut self, drums: bool) {
        if self.drums != drums {
            self.piano.let_go();
            self.piano.forget_arrows();
            self.drums = drums;
        }
    }

    /// Shows the pads of a rack, or goes back to what the drums or piano show.
    pub fn show_rack(&mut self, rack: Option<RackKeys>) -> bool {
        if self.rack == rack {
            return false;
        }
        if self.rack.is_some() != rack.is_some() {
            self.piano.let_go();
            self.piano.forget_arrows();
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
        self.piano.pitch(semitones)
    }

    /// Goes back to the octave that they start in.
    pub fn go_home(&mut self) {
        self.piano.go_home();
    }

    /// Moves the piano by an octave, as far as there are pitches. Returns whether it
    /// moved. The pads have no octaves.
    pub fn move_octave(&mut self, up: bool) -> bool {
        self.shows_piano() && self.piano.move_octave(up)
    }

    /// Lights an arrow while its letter is down. `None` when it comes up. Returns
    /// whether it changed.
    pub fn press_arrow(&mut self, up: Option<bool>) -> bool {
        self.piano.press_arrow(up)
    }

    /// The first and last pitch of the piano.
    pub fn range(&self) -> (u8, u8) {
        self.piano.range()
    }

    fn shows_piano(&self) -> bool {
        !self.drums && self.rack.is_none()
    }

    /// The key or pad at a point measured from the top left corner of the widget.
    fn pitch_at(&self, size: Size, point: [f32; 2]) -> Option<u8> {
        if self.shows_piano() {
            return self.piano.pitch_at(size, point);
        }
        self.pad_under(size, point).map(|(pitch, _)| pitch)
    }

    /// The pad at a point, and its area.
    fn pad_under(&self, size: Size, point: [f32; 2]) -> Option<(u8, Rect)> {
        let body = self.body(size.area());
        if let Some(rack) = &self.rack {
            let places = (0..BANK).map(|i| (rack.first + i, rack_rect(body, usize::from(i))));
            return { places }.find(|(_, pad)| pad.contains(point));
        }
        let pads = PLACES.iter().zip(0..);
        let mut pads = pads.map(|(place, i)| (place.pitch, pad_rect(body, i)));
        pads.find(|(_, pad)| pad.contains(point))
    }

    fn paint_pads(&self, whole: Rect, theme: Theme, scene: &mut Scene) {
        for (i, place) in PLACES.iter().enumerate() {
            let pad = pad_rect(whole, i);
            let lit = self.piano.lit() & (1 << place.pitch) != 0;
            let strength = self.piano.strength(place.pitch);
            let faint = strength < 0.7;
            let (fill, name_ink, letter_ink) = if lit && faint {
                let fill = theme.control().mix(theme.accent(), strength);
                (fill, theme.text(), theme.text())
            } else if lit {
                let fill = theme.control().mix(theme.accent(), strength);
                (fill, theme.on_accent(), theme.on_accent())
            } else {
                (theme.control(), theme.text(), theme.faint_text())
            };
            scene.fill(pad, look::RADIUS, fill);
            let (Some(name), Some(letter)) =
                (self.names.get(i), self.piano.letter(usize::from(PADS[i])))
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
            let (fill, ink) = if self.piano.lit() & (1 << pitch) != 0 {
                let strength = self.piano.strength(pitch);
                let ink = if strength < 0.7 {
                    theme.text()
                } else {
                    theme.on_accent()
                };
                (theme.control().mix(theme.accent(), strength), ink)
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
        self.piano.is_pressed()
    }

    /// Lights the keys that are down, one bit for each pitch. Returns whether it
    /// changed.
    pub fn light(&mut self, pitches: u128) -> bool {
        self.piano.light(pitches)
    }

    /// Takes what the pointer did since the last call, in order.
    pub fn take_presses(&mut self) -> Vec<Press> {
        self.piano.take_presses()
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

impl Widget for Keys {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        let size = self.piano.layout(ctx, max);
        if self.names.is_empty() {
            let names = PLACES.iter().map(|place| place.name);
            self.names = names
                .map(|name| ctx.text.layout(name, look::SMALL_TEXT, None))
                .collect();
        }
        if let Some(velocity) = self.touch.filter(|_| self.touch_words.is_none()) {
            let words = format!("Touch {velocity}");
            self.touch_words = Some(ctx.text.layout(&words, look::SMALL_TEXT, None));
        }
        let width = self.body(Rect::new(0.0, 0.0, max.w, 0.0)).w;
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
        size
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) -> Handled {
        if self.shows_piano() {
            return self.piano.event(ctx, event);
        }
        match *event {
            Event::PointerDown { point, .. } => {
                self.piano
                    .point_at(self.pad_under(ctx.size(), point), point[1]);
            }
            Event::PointerMove { point } => {
                if !self.piano.is_pressed() {
                    return Handled::No;
                }
                self.piano
                    .point_at(self.pad_under(ctx.size(), point), point[1]);
            }
            Event::PointerUp { .. } | Event::PointerCancel => self.piano.let_go(),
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
        self.piano.paint(ctx, scene);
    }

    fn pointer_shape(&self, at: Pointing) -> PointerShape {
        if self.shows_piano() {
            return self.piano.pointer_shape(at);
        }
        if self.piano.is_pressed() || self.pitch_at(at.size, at.point).is_some() {
            PointerShape::Hand
        } else {
            PointerShape::Usual
        }
    }

    fn access(&self, node: &mut accesskit::Node) {
        self.piano.access(node);
    }
}

#[cfg(test)]
pub mod tests {
    use fq_gfx::{Color, TextSystem};
    use fq_ui::{
        piano::{ARROW, BLACK_HEIGHT, LAST_FIRST, LETTERS, arrow_rect, is_black, name},
        tree::{Clipboard, Modifiers, Services, Tree},
    };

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
            while s.keys().range().0 != if up { LAST_FIRST } else { 0 } {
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
                    let name = name(pitch);
                    let expected = s.text.layout(&name, look::TINY_TEXT, None);
                    let size = s.size;
                    let key = s.keys().piano.key_rect(size.area(), pitch);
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
            let row = if is_black(semitones) { black } else { white };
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
            let all = Piano::new().in_drawing_order().count();
            let black = Piano::new()
                .in_drawing_order()
                .filter(|p| is_black(*p))
                .count();
            assert_eq!(count(theme.white_key()), all - black, "{theme:?}");
            assert_eq!(count(theme.black_key()), black, "{theme:?}");
        }
    }

    #[test]
    fn only_light_draws_a_line_around_its_white_keys() {
        let mut keys = Keys::new();
        let mut pitches = keys.piano.in_drawing_order().collect::<Vec<_>>();
        let lit = *pitches.iter().find(|p| !is_black(**p)).unwrap();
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
                let lined = theme == Theme::Light && *pitch != lit && !is_black(*pitch);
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
            assert!(!keys.piano.can_move(up) && keys.piano.can_move(!up));
            let first = if up { 108 } else { 0 };
            let ends = (keys.pitch(0), keys.pitch(16));
            assert_eq!(ends, (Some(first), Some(first + 16)));
            let highest = if up { 127 } else { 23 };
            assert_eq!(keys.piano.in_drawing_order().min(), Some(first));
            assert_eq!(keys.piano.in_drawing_order().max(), Some(highest));
        }
    }

    #[test]
    fn every_key_can_be_pressed() {
        let mut keys = Keys::new();
        while keys.move_octave(false) {}
        loop {
            for pitch in keys.piano.in_drawing_order() {
                let key = keys.piano.key_rect(SIZE.area(), pitch);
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
        let c = keys.piano.key_rect(SIZE.area(), 48);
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
            let key = pitch.map(|pitch| (pitch, Rect::new(0.0, 0.0, 10.0, 100.0)));
            keys.piano.point_at(key, 75.0);
        }
        keys.piano.let_go();
        keys.piano.let_go();
        let down = |pitch| Press::Down {
            pitch,
            loudness: Some(100),
        };
        let expected = [down(48), down(50), Press::Up, down(52), Press::Up];
        assert_eq!(keys.take_presses(), expected);
        assert_eq!(keys.take_presses(), []);
    }
}
