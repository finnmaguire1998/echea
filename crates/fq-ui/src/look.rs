//! How everything looks: colours by purpose, sizes and text styles.
//!
//! This is the only place that names a colour. Each [`Theme`] has its own, and
//! `docs/design/README.md` has the same table for people to read.

use fq_gfx::{Color, Primitive, Rect, Scene, TextStyle};

/// Labels and values on controls.
pub const TEXT: TextStyle = TextStyle {
    size: 12.5,
    weight: 400.0,
};
/// Buttons, and anything else that should stand out a little.
pub const STRONG_TEXT: TextStyle = TextStyle {
    size: 12.5,
    weight: 500.0,
};
/// Hints and messages.
pub const SMALL_TEXT: TextStyle = TextStyle {
    size: 11.0,
    weight: 400.0,
};
/// Names inside a grid.
pub const TINY_TEXT: TextStyle = TextStyle {
    size: 10.0,
    weight: 400.0,
};
/// Where the song is, in the top bar.
pub const POSITION_TEXT: TextStyle = TextStyle {
    size: 15.0,
    weight: 500.0,
};

pub const CONTROL_HEIGHT: f32 = 24.0;
/// At each side of a menu, a tab or a field.
pub const PADDING: f32 = 12.0;
/// At each side of a button.
pub const BUTTON_PADDING: f32 = 8.0;
/// A button that shows only an icon.
pub const ICON_BUTTON_WIDTH: f32 = 28.0;
pub const RADIUS: f32 = 6.0;
pub const NOTE_RADIUS: f32 = 4.0;
/// Space between a control and its focus ring, and the ring's thickness.
const RING: f32 = 2.0;

/// How many colours there are for tracks.
pub const TRACKS: u8 = 8;

/// How much of its strength the shape of loudness keeps in a clip that is not playing. Less
/// than the clip itself, so that the small notes stay easy to see in Light.
pub const RESTING_LOUDNESS: f32 = 0.5;

/// [`Theme::panel`] in each theme.
const PANEL: [u32; 3] = [0x151516, 0x080809, 0xFFFFFF];

/// Every colour in the window.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Theme {
    #[default]
    Charcoal,
    Black,
    Light,
}

impl Theme {
    pub const ALL: [Self; 3] = [Self::Charcoal, Self::Black, Self::Light];

    pub fn name(self) -> &'static str {
        match self {
            Self::Charcoal => "Charcoal",
            Self::Black => "Black",
            Self::Light => "Light",
        }
    }

    /// Whether text is light on dark.
    pub fn is_dark(self) -> bool {
        self != Self::Light
    }

    /// Chooses from one colour for each theme, in the order of [`Self::ALL`].
    fn pick(self, colors: [u32; 3]) -> Color {
        Color::hex(self.pick_hex(colors))
    }

    fn pick_hex(self, [charcoal, black, light]: [u32; 3]) -> u32 {
        match self {
            Self::Charcoal => charcoal,
            Self::Black => black,
            Self::Light => light,
        }
    }

    /// Behind everything.
    pub fn window(self) -> Color {
        self.pick([0x1C1C1E, 0x0D0D0E, 0xF6F6F7])
    }

    /// An area set apart from the window. Also the rows for white piano keys.
    pub fn panel(self) -> Color {
        self.pick(PANEL)
    }

    /// Rows for black piano keys.
    pub fn black_keys(self) -> Color {
        self.pick([0x121213, 0x0C0C0D, 0xF9F9FA])
    }

    /// Behind the row of a note that is being played.
    pub fn lit_row(self) -> Color {
        self.pick([0x252D37, 0x1B232C, 0xD4E9FE])
    }

    /// A control at rest.
    pub fn control(self) -> Color {
        self.pick([0x2A2A2C, 0x1E1E20, 0xE8E8EA])
    }

    pub fn control_hovered(self) -> Color {
        self.pick([0x353538, 0x29292B, 0xDDDDE0])
    }

    /// Stands out from every other control, so that a click is easy to see: darker in
    /// Light, and brighter in the dark themes, which have nowhere darker to go.
    pub fn control_pressed(self) -> Color {
        self.pick([0x606065, 0x5C5C61, 0x9E9EA5])
    }

    /// An icon that is on, even under the pointer.
    pub fn control_on(self) -> Color {
        self.pick([0x3F3F42, 0x353538, 0xD2D2D6])
    }

    /// The main control on a screen, and anything filled in to show a value.
    pub fn accent(self) -> Color {
        self.pick([0x658EBA, 0x658EBA, 0x446C95])
    }

    pub fn accent_hovered(self) -> Color {
        self.pick([0x729CC8, 0x729CC8, 0x386189])
    }

    pub fn accent_pressed(self) -> Color {
        self.pick([0x9CC4EE, 0x9CC4EE, 0x1B3857])
    }

    /// Text and icons on top of [`accent`](Self::accent).
    pub fn on_accent(self) -> Color {
        self.pick([0x0B0B0C, 0x0B0B0C, 0xFFFFFF])
    }

    pub fn text(self) -> Color {
        self.pick([0xE4E4E5, 0xE2E2E3, 0x28282A])
    }

    /// Text that matters less, such as labels and hints.
    pub fn faint_text(self) -> Color {
        self.pick([0xA0A0A3, 0x99999C, 0x606064])
    }

    /// Behind selected text and list items.
    pub fn selection(self) -> Color {
        self.pick([0x384F68, 0x334A62, 0xB8D1EB])
    }

    /// The outline of somewhere to type or choose.
    pub fn field_edge(self) -> Color {
        self.pick([0x3A3A3D, 0x303033, 0xCFCFD2])
    }

    /// Around whatever has the keyboard, once a key is used.
    pub fn focus_ring(self) -> Color {
        self.pick([0xA0A0A3, 0x99999C, 0x77777B])
    }

    /// The icon of something that is recording: a calm red.
    pub fn recording(self) -> Color {
        self.pick([0xD67066, 0xD67066, 0xB33832])
    }

    /// Below whatever floats above the window.
    pub fn shadow(self) -> Color {
        Color::hex(0x000000).with_opacity(match self {
            Self::Charcoal => 0.45,
            Self::Black => 0.60,
            Self::Light => 0.16,
        })
    }

    pub fn slider_track(self) -> Color {
        self.pick([0x3F3F42, 0x353538, 0xCACACE])
    }

    /// Shows how far something is scrolled.
    pub fn scroll_bar(self) -> Color {
        self.pick([0x808084, 0x77777B, 0x7C7C81])
    }

    /// An empty step of a beat, on the panel.
    pub fn step(self) -> Color {
        self.pick([0x2A2A2C, 0x1E1E20, 0xE2E2E5])
    }

    /// The same in every second beat, so that steps are easy to count.
    pub fn step_between(self) -> Color {
        self.pick([0x202022, 0x141415, 0xEFEFF1])
    }

    /// The grid's faintest line.
    pub fn step_line(self) -> Color {
        self.pick([0x1E1E1F, 0x121213, 0xF3F3F4])
    }

    pub fn beat_line(self) -> Color {
        self.pick([0x272728, 0x1B1B1C, 0xE8E8E9])
    }

    pub fn bar_line(self) -> Color {
        self.pick([0x343435, 0x282829, 0xD6D6D7])
    }

    /// Where a click would add a note, and notes that a drop would change, on a track with
    /// this place in the palette.
    pub fn faint_track_note(self, place: u8) -> Color {
        self.track(place)
            .with_opacity(if self.is_dark() { 0.35 } else { 0.65 })
    }

    pub fn chosen_note(self) -> Color {
        self.pick([0xFAFAFB, 0xFAFAFB, 0x101012])
    }

    pub fn playhead(self) -> Color {
        self.pick([0xDCDCDD, 0xDADADB, 0x333335])
    }

    /// Behind the controls of one device.
    pub fn card(self) -> Color {
        self.pick([0x232325, 0x161617, 0xFFFFFF])
    }

    /// Behind the chosen row of a list of tracks.
    pub fn chosen_row(self) -> Color {
        self.pick([0x29292A, 0x1A1A1B, 0xEBEBEC])
    }

    /// An on-screen piano key, and the letters on a black one. Light in every theme.
    pub fn white_key(self) -> Color {
        self.pick([0xEDEDEF, 0xEDEDEF, 0xFFFFFF])
    }

    /// Dark in every theme. Also the letters on a white key.
    pub fn black_key(self) -> Color {
        self.pick([0x1C1C1E, 0x0D0D0E, 0x28282A])
    }

    /// A thin line just inside each white key, for a theme whose window is nearly as light
    /// as the keys.
    pub fn white_key_edge(self) -> Option<Color> {
        (self == Self::Light).then(|| self.field_edge())
    }

    /// A note of this velocity, from 1 to 127, on a track with this place in the palette.
    /// Softer ones are fainter. They are solid, so that lines never show through. Even the
    /// loudest is a little faint, to look different from chosen ones.
    pub fn track_note(self, place: u8, velocity: u8) -> Color {
        let (least, most) = match self {
            Self::Charcoal | Self::Black => (0.54, 0.88),
            Self::Light => (0.89, 0.93),
        };
        self.faded(self.track(place), least, most, velocity)
    }

    /// A chosen note of this velocity. Even the softest stands out more than any that is not
    /// chosen.
    pub fn chosen_note_at(self, velocity: u8) -> Color {
        let least = if self.is_dark() { 0.8 } else { 0.95 };
        self.faded(self.chosen_note(), least, 1.0, velocity)
    }

    /// A colour that has stepped back, where `strength` is the part that it keeps, from 0
    /// to 1. It is mixed with the panel rather than made see-through, so that notes stay
    /// solid and lines never show through them.
    pub fn resting(self, Color(color): Color, strength: f32) -> Color {
        let Color(back) = self.panel();
        let mixed = |i: usize| {
            if strength >= 1.0 || i == 3 {
                color[i]
            } else {
                // A colour's parts already have its opacity in them.
                color[i] * strength + back[i] * color[3] * (1.0 - strength)
            }
        };
        Color([0, 1, 2, 3].map(mixed))
    }

    /// Mixes a colour with the panel. The softest velocity keeps `least` of it, and the
    /// loudest `most`.
    fn faded(self, Color(color): Color, least: f32, most: f32, velocity: u8) -> Color {
        let loudness = f32::from(velocity.saturating_sub(1)) / 126.0;
        let part = (least + (most - least) * loudness).min(most);
        let Color(back) = self.panel();
        Color([0, 1, 2, 3].map(|i| color[i] * part + back[i] * (1.0 - part)))
    }

    /// Behind a clip: a soft tint of [`track`](Self::track), for large areas.
    pub fn clip(self, place: u8) -> Color {
        let part = if self.is_dark() { 0.35 } else { 0.25 };
        let [track, panel] = [track_hex(place), PANEL].map(|colors| self.pick_hex(colors));
        // Ordinary values, as design tools mix them. Mixing light gives stronger tints.
        let channel = |shift: u32| {
            let [track, panel] = [track, panel].map(|color| (color >> shift & 0xFF) as f32);
            ((track * part + panel * (1.0 - part)).round() as u32) << shift
        };
        Color::hex(channel(16) | channel(8) | channel(0))
    }

    /// The soft shape of a track's loudness, behind the notes of its clips.
    pub fn loudness(self, place: u8) -> Color {
        self.track(place)
            .with_opacity(if self.is_dark() { 0.15 } else { 0.25 })
    }

    /// A thin line around the block of a muted track, for a theme whose faint tints are hard
    /// to see.
    pub fn muted_clip_edge(self, place: u8) -> Option<Color> {
        (self == Self::Light).then(|| self.track(place).with_opacity(0.7))
    }

    /// A track's colour, by its place in the palette. After the last, they start again.
    /// Neighbours are far apart, because new tracks take them in this order.
    pub fn track(self, place: u8) -> Color {
        self.pick(track_hex(place))
    }

    /// The colour of one of a synth's two waves, on a track with this place in the palette.
    /// The first has the track's own, and the second is closer to the colour of words.
    pub fn wave(self, place: u8, wave: usize) -> Color {
        let track = self.track(place);
        if wave == 0 {
            track
        } else {
            track.mix(self.text(), 0.65)
        }
    }
}

/// [`Theme::track`] in each theme.
fn track_hex(place: u8) -> [u32; 3] {
    match place % TRACKS {
        0 => [0xCF8A7E, 0xCF8A7E, 0x693609],
        1 => [0x89D3B3, 0x89D3B3, 0x06726E],
        2 => [0xA792CD, 0xA792CD, 0x5D325F],
        3 => [0xE3B980, 0xE3B980, 0x6F641D],
        4 => [0x54ADBD, 0x54ADBD, 0x004B6B],
        5 => [0xEBAACE, 0xEBAACE, 0x8E4C57],
        6 => [0x97A767, 0x97A767, 0x215124],
        _ => [0x9BC4F9, 0x9BC4F9, 0x595D96],
    }
}

/// A ring just outside `rect`, to show that it has the keyboard. Leave
/// [`RING_REACH`] points free around the control.
pub fn ring(scene: &mut Scene, theme: Theme, rect: Rect, radius: f32) {
    scene.push(Primitive::Quad {
        rect: Rect::new(
            rect.x - RING_REACH,
            rect.y - RING_REACH,
            rect.w + 2.0 * RING_REACH,
            rect.h + 2.0 * RING_REACH,
        ),
        radius: radius + RING_REACH,
        fill: Color::TRANSPARENT,
        border: RING,
        border_color: theme.focus_ring(),
    });
}

/// How far a focus ring reaches outside its control.
pub const RING_REACH: f32 = 2.0 * RING;

/// Somewhere to type or choose.
pub(crate) fn field(scene: &mut Scene, theme: Theme, rect: Rect, focused: bool) {
    scene.push(Primitive::Quad {
        rect,
        radius: RADIUS,
        fill: theme.panel(),
        border: 1.0,
        border_color: theme.field_edge(),
    });
    if focused {
        ring(scene, theme, rect, RADIUS);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How strongly two solid colours differ, from 1 to 21, as defined by the
    /// Web Content Accessibility Guidelines.
    fn contrast(a: Color, b: Color) -> f32 {
        let light = |Color([r, g, b, _])| 0.2126 * r + 0.7152 * g + 0.0722 * b + 0.05;
        let (a, b): (f32, f32) = (light(a), light(b));
        a.max(b) / a.min(b)
    }

    #[test]
    fn text_is_easy_to_read_on_everything_behind_it() {
        for theme in Theme::ALL {
            for back in [
                theme.window(),
                theme.panel(),
                theme.control(),
                theme.control_hovered(),
                theme.control_pressed(),
                theme.control_on(),
                theme.selection(),
            ] {
                assert!(contrast(theme.text(), back) >= 4.5, "text on {back:?}");
            }
            for back in [
                theme.window(),
                theme.panel(),
                theme.black_keys(),
                theme.chosen_row(),
            ] {
                assert!(
                    contrast(theme.faint_text(), back) >= 4.5,
                    "faint on {back:?}"
                );
            }
            for back in [
                theme.accent(),
                theme.accent_hovered(),
                theme.accent_pressed(),
            ] {
                assert!(
                    contrast(theme.on_accent(), back) >= 4.5,
                    "label on {back:?}"
                );
            }
        }
    }

    #[test]
    fn marks_stand_out_from_what_they_lie_on() {
        for theme in Theme::ALL {
            for back in [theme.panel(), theme.black_keys(), theme.lit_row()] {
                for mark in [theme.chosen_note(), theme.playhead()] {
                    assert!(contrast(mark, back) >= 3.0, "{mark:?} on {back:?}");
                }
            }
            // A gap keeps it off the control itself.
            for back in [theme.window(), theme.panel(), theme.control()] {
                assert!(
                    contrast(theme.focus_ring(), back) >= 3.0,
                    "ring on {back:?}"
                );
            }
        }
    }

    #[test]
    fn hits_stand_out_from_every_empty_step() {
        for theme in Theme::ALL {
            for empty in [theme.step(), theme.step_between()] {
                assert!(contrast(empty, theme.panel()) >= 1.08, "{theme:?}");
                assert!(contrast(theme.chosen_note(), empty) >= 3.0);
                for place in 0..TRACKS {
                    let hit = contrast(theme.track_note(place, 127), empty);
                    assert!(hit >= 3.0, "{theme:?}, {place}: {hit}");
                    // What is behind the colour of a soft hit.
                    let behind = contrast(theme.clip(place), empty);
                    assert!(behind >= 1.09, "{theme:?}, {place}: {behind}");
                }
            }
        }
    }

    #[test]
    fn a_press_and_a_switch_are_easy_to_see() {
        for theme in Theme::ALL {
            let over = theme.control_hovered();
            for (color, back, least) in [
                (theme.control_pressed(), over, 1.9),
                (theme.accent_pressed(), theme.accent_hovered(), 1.5),
                (theme.control_on(), theme.window(), 1.35),
                (theme.control_on(), over, 1.1),
            ] {
                let contrast = contrast(color, back);
                assert!(contrast >= least, "{theme:?}: {contrast} for {color:?}");
            }
        }
    }

    #[test]
    fn recording_is_easy_to_see_on_its_button() {
        for theme in Theme::ALL {
            // It never lies on the colour of a press. See `Button::colors`.
            for back in [theme.control(), theme.control_hovered(), theme.control_on()] {
                let contrast = contrast(theme.recording(), back);
                assert!(contrast >= 3.0, "{theme:?}: {contrast} on {back:?}");
            }
        }
    }

    /// How far apart two colours look, in Oklab, where 0.02 can just be noticed.
    fn apart(a: Color, b: Color) -> f32 {
        let lab = |Color([r, g, b, _])| {
            let l = (0.412_22 * r + 0.536_33 * g + 0.051_45 * b).cbrt();
            let m = (0.211_9 * r + 0.680_7 * g + 0.107_4 * b).cbrt();
            let s = (0.088_3 * r + 0.281_72 * g + 0.629_98 * b).cbrt();
            [
                0.210_45 * l + 0.793_62 * m - 0.004_07 * s,
                1.978 * l - 2.428_59 * m + 0.450_59 * s,
                0.025_9 * l + 0.782_77 * m - 0.808_68 * s,
            ]
        };
        let (one, two): ([f32; 3], [f32; 3]) = (lab(a), lab(b));
        let squares = [0, 1, 2].map(|i: usize| (one[i] - two[i]).powi(2));
        squares.iter().sum::<f32>().sqrt()
    }

    #[test]
    fn the_row_of_a_played_note_stands_out() {
        for theme in Theme::ALL {
            for back in [theme.panel(), theme.black_keys()] {
                let apart = apart(theme.lit_row(), back);
                assert!(apart >= 0.06, "{theme:?}: {apart} from {back:?}");
            }
        }
    }

    #[test]
    fn tracks_are_easy_to_see_and_to_tell_apart() {
        for theme in Theme::ALL {
            for a in 0..TRACKS {
                for back in [theme.panel(), theme.chosen_row(), theme.card()] {
                    assert!(contrast(theme.track(a), back) >= 4.5, "{a} on {back:?}");
                }
                for b in 0..a {
                    let apart = apart(theme.track(a), theme.track(b));
                    assert!(apart >= 0.12, "{a} and {b} are {apart} apart");
                }
            }
            assert_eq!(theme.track(TRACKS), theme.track(0));
            assert!(contrast(theme.text(), theme.chosen_row()) >= 4.5);
            assert!(contrast(theme.faint_text(), theme.card()) >= 4.5);
        }
    }

    #[test]
    fn both_waves_are_easy_to_read_and_to_tell_apart() {
        for theme in Theme::ALL {
            for place in 0..TRACKS {
                let waves = [0, 1].map(|wave| theme.wave(place, wave));
                assert_eq!(waves[0], theme.track(place));
                for wave in waves {
                    for back in [theme.window(), theme.panel(), theme.card(), theme.control()] {
                        let contrast = contrast(wave, back);
                        assert!(contrast >= 4.5, "{theme:?}, {place}: {contrast}");
                    }
                }
                let apart = apart(waves[0], waves[1]);
                assert!(apart >= 0.06, "{theme:?}, {place}: {apart}");
            }
        }
    }

    #[test]
    fn clips_are_soft_tints_of_their_tracks() {
        // Parts of the ordinary values that design tools use, not of the light.
        let tints = [
            [
                0x563E3A, 0x3E584D, 0x484156, 0x5D4E3B, 0x2B4A50, 0x604956, 0x434832, 0x445265,
            ],
            [
                0x4E3632, 0x354F45, 0x40384E, 0x554633, 0x234248, 0x57414E, 0x3A402A, 0x3B4A5D,
            ],
            [
                0xDACDC2, 0xC1DCDB, 0xD7CCD7, 0xDBD8C7, 0xBFD2DA, 0xE3D2D5, 0xC8D4C8, 0xD6D7E5,
            ],
        ];
        for (theme, tints) in Theme::ALL.into_iter().zip(tints) {
            for (place, tint) in (0..).zip(tints) {
                let clip = theme.clip(place);
                assert_eq!(clip, Color::hex(tint), "{theme:?} {place}");
                assert_eq!(clip, theme.clip(place + TRACKS));
                // The playhead crosses it.
                assert!(contrast(theme.playhead(), clip) >= 3.0, "{theme:?} {place}");
            }
        }
    }

    #[test]
    fn small_notes_are_easy_to_see_over_the_shape_of_loudness() {
        for (theme, place) in every_track() {
            let over = |Color(top): Color, Color(back): Color| {
                Color([0, 1, 2, 3].map(|i| top[i] + back[i] * (1.0 - top[3])))
            };
            let [fill, marks] = [theme.clip(place), theme.track(place)];
            let shape = theme.loudness(place);
            let least = contrast(marks, over(shape, fill));
            assert!(least >= 2.5, "{theme:?} {place}: {least}");
            // A clip that is not playing.
            let [fill, marks] = [fill, marks].map(|c| theme.resting(c, 0.8));
            // The shape fades with the clip.
            let shape = shape.with_opacity(RESTING_LOUDNESS);
            let least = contrast(marks, over(shape, fill));
            assert!(least >= 2.0, "{theme:?} {place}, resting: {least}");
        }
    }

    #[test]
    fn faint_notes_are_easy_to_see_but_not_like_real_ones() {
        for (theme, place) in every_track() {
            let Color(faint) = theme.faint_track_note(place);
            for back in [theme.panel(), theme.black_keys(), theme.lit_row()] {
                let Color(behind) = back;
                let seen = Color([0, 1, 2, 3].map(|i| faint[i] + behind[i] * (1.0 - faint[3])));
                let softest = theme.track_note(place, 1);
                let name = format!("{theme:?} {place} on {back:?}");
                assert!(contrast(seen, back) >= 2.0, "{name}");
                assert!(contrast(seen, softest) >= 1.2, "{name}");
            }
        }
    }

    fn every_track() -> impl Iterator<Item = (Theme, u8)> {
        let themes = Theme::ALL.into_iter();
        themes.flat_map(|theme| (0..TRACKS).map(move |place| (theme, place)))
    }

    #[test]
    fn a_resting_note_is_fainter_but_still_easy_to_see() {
        for (theme, place) in every_track() {
            let back = theme.panel();
            let resting = |velocity| theme.resting(theme.track_note(place, velocity), 0.7);
            for velocity in 1..=127 {
                let least = contrast(resting(velocity), back);
                assert!(least >= 2.0, "{theme:?} {place} {velocity}: {least}");
                let normal = contrast(theme.track_note(place, velocity), back);
                assert!(least <= normal, "{theme:?} {place} {velocity}");
                if velocity > 1 {
                    assert!(contrast(resting(velocity - 1), back) < least);
                }
            }
            // A see-through colour stays as see-through, and no brighter than that allows.
            let faint = theme.track(place).with_opacity(0.5);
            let Color(rested) = theme.resting(faint, 0.7);
            assert!(rested.iter().all(|part| *part <= 0.5), "{theme:?} {place}");
            // At full strength, nothing changes.
            let note = theme.track_note(place, 90);
            assert_eq!(theme.resting(note, 1.0), note);
        }
    }

    #[test]
    fn soft_notes_are_fainter_but_easy_to_see() {
        for (theme, place) in every_track() {
            let usual = |velocity| theme.track_note(place, velocity);
            let chosen = |velocity| theme.chosen_note_at(velocity);
            for back in [theme.panel(), theme.black_keys(), theme.lit_row()] {
                for look in [&usual as &dyn Fn(u8) -> Color, &chosen] {
                    let least = contrast(look(1), back);
                    assert!(least >= 3.0, "{theme:?} {place}: {least} on {back:?}");
                    for velocity in 2..=127 {
                        let [softer, louder] = [velocity - 1, velocity].map(look);
                        assert!(contrast(softer, back) < contrast(louder, back));
                    }
                }
            }
            assert_eq!(chosen(127), theme.chosen_note());
            assert_eq!(usual(100), theme.track_note(place + TRACKS, 100));
            // The softest that is chosen still stands out from the loudest that is not.
            let apart = contrast(chosen(1), usual(127));
            assert!(apart >= 1.5, "{theme:?} {place}: {apart}");
        }
    }

    #[test]
    fn menus_and_scroll_bars_are_easy_to_see() {
        for theme in Theme::ALL {
            for back in [theme.window(), theme.panel(), theme.control()] {
                assert!(contrast(theme.scroll_bar(), back) >= 3.0, "bar on {back:?}");
            }
            // Shortcuts beside the items of a menu.
            assert!(contrast(theme.faint_text(), theme.control()) >= 4.5);
        }
    }

    #[test]
    fn piano_keys_look_like_piano_keys() {
        // How light a colour is, from 0 to 1.
        let light = |Color([r, g, b, _])| 0.2126 * r + 0.7152 * g + 0.0722 * b;
        for theme in Theme::ALL {
            let (white, black) = (theme.white_key(), theme.black_key());
            assert!(light(white) > 0.8 && light(black) < 0.03, "{theme:?}");
            assert!(contrast(white, black) >= 3.0, "{theme:?}");
            for (letter, key) in [
                (black, white),
                (white, black),
                (theme.on_accent(), theme.accent()),
            ] {
                assert!(contrast(letter, key) >= 4.5, "{letter:?} on {key:?}");
            }
        }
    }

    #[test]
    fn each_theme_is_as_light_as_it_says() {
        assert_eq!(Theme::default(), Theme::Charcoal);
        for theme in Theme::ALL {
            let [Color(text), Color(window)] = [theme.text(), theme.window()];
            assert_eq!(theme.is_dark(), text[1] > window[1], "{theme:?}");
        }
        let names = Theme::ALL.map(Theme::name);
        assert_eq!(names, ["Charcoal", "Black", "Light"]);
    }
}
