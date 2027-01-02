//! The strip below the list of files, about the chosen one: its name and length, a picture
//! of its sound, how loud it is heard, and what will happen to it.
//!
//! It only shows what the studio tells it to. It is always as high, so that the list above
//! it never jumps.

use std::sync::Arc;

use fq_gfx::{Color, Rect, Scene, TextLayout, TextSystem};
use fq_model::{Key, TrackInfo};
use fq_ui::{
    accesskit,
    help::Help,
    icon::Icon,
    look,
    menu::{MenuButton, MenuItem},
    slider::Slider,
    tree::{
        Action, Event, EventCtx, Handled, LayoutCtx, PaintCtx, PointerShape, Pointing, Size, Tree,
        Widget, WidgetId,
    },
};

use crate::{
    file_browser::{dots, shorten_middle},
    file_key,
    instruments::INSET,
    song_area::draw_text,
    track_list::shorten,
};

/// The whole strip, with the line above it.
pub const HEIGHT: f32 = 164.0;
/// Above the first row.
const ABOVE: f32 = 8.0;
/// The name and the length.
const NAME_ROW: f32 = 20.0;
/// ▸ and the picture.
const PICTURE_ROW: f32 = 36.0;
/// The volume and "⋯".
const VOLUME_ROW: f32 = 28.0;
/// Each line of words.
const WORDS_ROW: f32 = 16.0;
const VOLUME_WIDTH: f32 = 96.0;
const MENU_SIZE: f32 = 28.0;
/// The room for ▸, before the picture.
const PLAY_WIDTH: f32 = 28.0;
/// How high the tallest bar is.
const TALLEST: f32 = 28.0;
const BAR: f32 = 2.0;
const BETWEEN_BARS: f32 = 1.0;
/// Between the name and the length.
const NAME_GAP: f32 = 8.0;
/// The room for the chosen track's name in the menu.
const MENU_NAME: f32 = 220.0;
const LINE: f32 = 1.0;

/// The most pairs that a picture has.
pub const MOST_PAIRS: usize = 256;

/// The lowest and highest of each part of a sound, in order.
pub type Picture = Arc<[[f32; 2]]>;

/// The picture of a sound with these sides.
pub fn picture(left: &[f32], right: Option<&[f32]>) -> Picture {
    let count = left.len().min(MOST_PAIRS);
    (0..count)
        .map(|part| {
            let range = part * left.len() / count..(part + 1) * left.len() / count;
            let mut pair = extremes(&left[range.clone()]);
            if let Some(right) = right {
                let [low, high] = extremes(&right[range]);
                pair = [pair[0].min(low), pair[1].max(high)];
            }
            pair
        })
        .collect()
}

/// The lowest and highest sample, and 0.
fn extremes(samples: &[f32]) -> [f32; 2] {
    // Several at once, which the compiler turns into much faster code.
    const AT_ONCE: usize = 32;
    let (mut low, mut high) = ([0.0_f32; AT_ONCE], [0.0_f32; AT_ONCE]);
    let (groups, rest) = samples.as_chunks::<AT_ONCE>();
    for group in groups {
        for (low, &sample) in low.iter_mut().zip(group) {
            *low = if sample < *low { sample } else { *low };
        }
        for (high, &sample) in high.iter_mut().zip(group) {
            *high = if sample > *high { sample } else { *high };
        }
    }
    let low = low.iter().chain(rest).fold(0.0_f32, |a, b| a.min(*b));
    let high = high.iter().chain(rest).fold(0.0_f32, |a, b| a.max(*b));
    [low, high]
}

/// How loud each of this many bars is, from 0 to 1.
fn bars(picture: &[[f32; 2]], count: usize) -> Vec<f32> {
    let pairs = picture.len();
    if pairs == 0 {
        return Vec::new();
    }
    (0..count)
        .map(|bar| {
            let first = bar * pairs / count;
            let after = ((bar + 1) * pairs / count).max(first + 1);
            let share = &picture[first..after];
            let loudest = share
                .iter()
                .fold(0.0_f32, |peak, [low, high]| peak.max(-low).max(*high));
            loudest.min(1.0)
        })
        .collect()
}

/// Whether the chosen file is heard.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Playing {
    #[default]
    No,
    /// It starts at the next bar, or once it is read.
    Waits,
    Yes,
}

/// What the strip says about the chosen file.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Heard {
    /// As its row shows it.
    pub name: String,
    /// Such as "5.3 s · stereo", "Reading…", or why it cannot be read.
    pub about: String,
    /// It cannot be read, so there is nothing to play.
    pub refused: bool,
    /// Such as "90 → 120 bpm, pitch +5.0". It can be empty.
    pub tempo: String,
    /// The name of the track that it goes through, if that is muted. It is said in place of
    /// the tempo.
    pub muted: Option<String>,
    /// What Return does.
    pub returns: String,
    /// Such as "F minor. 4 semitones up fits your song, …", over two lines. It can be empty.
    pub key: String,
    pub playing: Playing,
    pub picture: Option<Picture>,
}

/// A line of words, and all of it if it was cut.
struct Line {
    layout: TextLayout,
    cut: Option<String>,
}

struct Shaped {
    width: f32,
    name: Line,
    length: Option<TextLayout>,
    tempo: Line,
    returns: Line,
    /// Over the last two rows, and all of it if it was cut.
    key: Line,
    /// Why it cannot be read, over the last two rows.
    refused: Option<TextLayout>,
}

/// What of the strip is at a point.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Part {
    Name,
    /// ▸ or ■.
    Play,
    Picture,
    Tempo,
    Returns,
    Key,
}

/// Sends [`Action::Pressed`] for a click on ▸, ■ or the picture.
#[derive(Default)]
struct FileStrip {
    heard: Option<Heard>,
    shaped: Option<Shaped>,
    pointer: Option<[f32; 2]>,
    pressed: bool,
}

fn line(words: &str, room: f32, text: &mut TextSystem) -> Line {
    let (shown, layout) = shorten(words, look::SMALL_TEXT, room, text);
    let cut = (shown != words).then(|| words.to_owned());
    Line { layout, cut }
}

impl FileStrip {
    fn shape(heard: &Heard, width: f32, text: &mut TextSystem) -> Shaped {
        let room = (width - 2.0 * INSET).max(0.0);
        let length = (!heard.refused && !heard.about.is_empty())
            .then(|| text.layout(&heard.about, look::SMALL_TEXT, None));
        let taken = length
            .as_ref()
            .map_or(0.0, |length| length.width() + NAME_GAP);
        let (shown, layout) = shorten_middle(&heard.name, look::STRONG_TEXT, room - taken, text);
        let cut = (shown != heard.name).then(|| heard.name.clone());
        let name = Line { layout, cut };
        let tempo = match &heard.muted {
            Some(track) => {
                let track = shorten(track, look::SMALL_TEXT, 0.3 * room, text).0;
                format!("“{track}” is muted, so you can't hear this.")
            }
            None => heard.tempo.clone(),
        };
        let key = shorten(&heard.key, look::SMALL_TEXT, 1.8 * room, text).0;
        let key = Line {
            cut: (key != heard.key).then(|| heard.key.clone()),
            layout: text.layout(&key, look::SMALL_TEXT, Some(room)),
        };
        let refused = heard.refused.then(|| {
            // It has two lines.
            let why = shorten(&heard.about, look::SMALL_TEXT, 1.8 * room, text).0;
            text.layout(&why, look::SMALL_TEXT, Some(room))
        });
        Shaped {
            width,
            name,
            length,
            tempo: line(&tempo, room, text),
            returns: line(&heard.returns, room, text),
            key,
            refused,
        }
    }

    fn at(&self, [x, y]: [f32; 2], width: f32) -> Option<Part> {
        let refused = self.heard.as_ref()?.refused;
        let across = (INSET - 4.0..width - INSET).contains(&x);
        let tops = [ABOVE, ABOVE + NAME_ROW];
        let words = ABOVE + NAME_ROW + PICTURE_ROW + VOLUME_ROW;
        match y {
            y if !across || y < tops[0] => None,
            y if y < tops[1] => Some(Part::Name),
            y if y < tops[1] + PICTURE_ROW && !refused => Some(if x < INSET + PLAY_WIDTH - 4.0 {
                Part::Play
            } else {
                Part::Picture
            }),
            y if (words..words + WORDS_ROW).contains(&y) => Some(Part::Tempo),
            y if (words + WORDS_ROW..words + 2.0 * WORDS_ROW).contains(&y) => Some(Part::Returns),
            y if (words + 2.0 * WORDS_ROW..words + 4.0 * WORDS_ROW).contains(&y) => Some(Part::Key),
            _ => None,
        }
    }

    fn plays(&self, point: [f32; 2], width: f32) -> bool {
        matches!(self.at(point, width), Some(Part::Play | Part::Picture))
    }
}

impl Widget for FileStrip {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        if self
            .shaped
            .as_ref()
            .is_none_or(|shaped| shaped.width != max.w)
        {
            let heard = self.heard.as_ref();
            self.shaped = heard.map(|heard| Self::shape(heard, max.w, ctx.text));
        }
        if let [volume, menu] = ctx.children()[..] {
            let top = ABOVE + NAME_ROW + PICTURE_ROW;
            let size = ctx.layout_child(volume, Size::new(VOLUME_WIDTH, VOLUME_ROW));
            ctx.place_child(volume, INSET, top + (VOLUME_ROW - size.h) / 2.0);
            let size = ctx.layout_child(menu, Size::new(MENU_SIZE, VOLUME_ROW));
            ctx.place_child(
                menu,
                max.w - INSET - size.w,
                top + (VOLUME_ROW - size.h) / 2.0,
            );
        }
        Size::new(max.w, HEIGHT)
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) -> Handled {
        let width = ctx.size().w;
        match *event {
            Event::PointerDown { point, .. } => {
                if !self.plays(point, width) {
                    return Handled::No;
                }
                self.pressed = true;
            }
            Event::PointerMove { point } => {
                if self.pointer.replace(point) != Some(point) {
                    ctx.redraw();
                }
            }
            Event::PointerUp { point } => {
                if !std::mem::take(&mut self.pressed) {
                    return Handled::No;
                }
                if self.plays(point, width) {
                    ctx.emit(Action::Pressed);
                }
            }
            Event::PointerCancel => self.pressed = false,
            _ => return Handled::No,
        }
        Handled::Yes
    }

    fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        let theme = ctx.theme();
        let Rect { x, y, w, .. } = ctx.rect();
        let (Some(heard), Some(shaped)) = (&self.heard, &self.shaped) else {
            return;
        };
        scene.fill(Rect::new(x, y, w, LINE), 0.0, theme.field_edge());
        let write = |top: f32, high: f32, layout: &TextLayout, color: Color, scene: &mut Scene| {
            let top = top + (high - layout.height()) / 2.0;
            let line = Rect::new(x + INSET, top, w - 2.0 * INSET, layout.height());
            draw_text(scene, layout, line, color);
        };
        let top = y + ABOVE;
        write(top, NAME_ROW, &shaped.name.layout, theme.text(), scene);
        if let Some(length) = &shaped.length {
            let left = x + w - INSET - length.width();
            let top = top + (NAME_ROW - length.height()) / 2.0;
            let area = Rect::new(left, top, length.width(), length.height());
            draw_text(scene, length, area, theme.faint_text());
        }
        let top = top + NAME_ROW;
        let middle = top + PICTURE_ROW / 2.0;
        if !heard.refused {
            let sign = [x + INSET + 6.0, middle];
            match heard.playing {
                Playing::No => Icon::Play.paint(scene, sign, theme.text()),
                Playing::Waits => dots(scene, sign, theme.text()),
                Playing::Yes => Icon::Stop.paint(scene, sign, theme.text()),
            }
        }
        if let Some(picture) = heard.picture.as_ref().filter(|_| !heard.refused) {
            let left = x + INSET + PLAY_WIDTH;
            let room = (x + w - INSET - left).max(0.0);
            let count = ((room + BETWEEN_BARS) / (BAR + BETWEEN_BARS)) as usize;
            for (place, loudness) in bars(picture, count).into_iter().enumerate() {
                let high = (loudness * TALLEST).max(LINE);
                let left = left + place as f32 * (BAR + BETWEEN_BARS);
                let bar = Rect::new(left, middle - high / 2.0, BAR, high);
                scene.fill(bar, 0.0, theme.faint_text());
            }
        }
        let top = top + PICTURE_ROW + VOLUME_ROW;
        if let Some(refused) = &shaped.refused {
            write(top, 2.0 * WORDS_ROW, refused, theme.faint_text(), scene);
        } else {
            for (row, words) in [&shaped.tempo, &shaped.returns].into_iter().enumerate() {
                let top = top + row as f32 * WORDS_ROW;
                write(top, WORDS_ROW, &words.layout, theme.faint_text(), scene);
            }
            let key = &shaped.key.layout;
            let area = Rect::new(
                x + INSET,
                top + 2.0 * WORDS_ROW,
                w - 2.0 * INSET,
                key.height(),
            );
            draw_text(scene, key, area, theme.faint_text());
        }
    }

    fn help(&self) -> Option<Help> {
        let shaped = self.shaped.as_ref()?;
        let heard = self.heard.as_ref()?;
        let name = match self.at(self.pointer?, shaped.width)? {
            Part::Name => shaped.name.cut.clone()?,
            Part::Play | Part::Picture if heard.playing == Playing::No => "Hear it".into(),
            Part::Play | Part::Picture => "Stop it".into(),
            Part::Tempo if shaped.refused.is_none() => shaped.tempo.cut.clone()?,
            Part::Returns if shaped.refused.is_none() => shaped.returns.cut.clone()?,
            Part::Key if shaped.refused.is_none() => shaped.key.cut.clone()?,
            Part::Tempo | Part::Returns => heard.about.clone(),
            Part::Key => return None,
        };
        Some(Help {
            name,
            ..Help::default()
        })
    }

    fn pointer_shape(&self, at: Pointing) -> PointerShape {
        if self.plays(at.point, at.size.w) {
            PointerShape::Hand
        } else {
            PointerShape::Usual
        }
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::GenericContainer);
        node.set_label("The chosen file");
    }
}

/// The items of the menu, by their place.
pub const IN_TIME: usize = 0;
pub const ON_TRACK: usize = 1;
pub const FIT_KEY: usize = 2;
/// The first of [`file_key::choices`], which show for a loop whose key is not known.
pub const FIRST_KEY: usize = 3;

/// What the items of the strip's menu say.
#[derive(Clone, Debug, PartialEq)]
pub struct MenuFor {
    pub in_time: bool,
    /// The chosen track, and whether files go through it.
    pub track: String,
    pub on_track: bool,
    pub fit_key: bool,
    /// For a loop whose key someone can choose: the one that is chosen, if any.
    pub choose: Option<Option<Key>>,
}

/// The widgets of the strip.
pub struct Strip {
    id: WidgetId,
    /// "Preview volume".
    volume: WidgetId,
    menu: WidgetId,
    /// What the menu was last made for.
    menu_for: Option<MenuFor>,
}

impl Strip {
    pub fn new(tree: &mut Tree, parent: WidgetId) -> Self {
        let id = tree.add(parent, FileStrip::default());
        let range = f64::from(TrackInfo::SILENT_DB)..=0.0;
        let volume = Slider::new("Preview volume", " dB", range, 1.0, 0.0)
            .bare()
            .usual(0.0)
            .tells();
        let volume = tree.add(id, volume);
        let menu = MenuButton::new("For the files you hear", Vec::new()).icon_only(Icon::More);
        let menu = tree.add(id, menu);
        Self {
            id,
            volume,
            menu,
            menu_for: None,
        }
    }

    pub fn id(&self) -> WidgetId {
        self.id
    }

    pub fn volume(&self) -> WidgetId {
        self.volume
    }

    pub fn menu(&self) -> WidgetId {
        self.menu
    }

    /// Ticks the menu's items. Returns whether that changed.
    pub fn set_menu(&mut self, tree: &mut Tree, wanted: MenuFor, text: &mut TextSystem) -> bool {
        if self.menu_for.as_ref() == Some(&wanted) {
            return false;
        }
        let track = shorten(&wanted.track, look::TEXT, MENU_NAME, text).0;
        let mut items = vec![
            MenuItem::new("Start in time with the song").ticked(wanted.in_time),
            MenuItem::new(format!("Through “{track}”")).ticked(wanted.on_track),
            MenuItem::new("Fit the song’s key").ticked(wanted.fit_key),
        ];
        if let Some(chosen) = wanted.choose {
            items.extend(file_key::choices().enumerate().map(|(place, key)| {
                let item = MenuItem::new(format!("This loop is in {}", key.name()));
                let item = item.ticked(chosen == Some(key));
                if place == 0 { item.line_above() } else { item }
            }));
        }
        self.menu_for = Some(wanted);
        let menu = tree.get_mut::<MenuButton>(self.menu);
        menu.expect("this widget is a menu").set_items(items);
        true
    }

    /// Shows this, or nothing if no file is chosen. Returns whether that changed.
    pub fn say(&self, tree: &mut Tree, heard: Option<Heard>) -> bool {
        if self.heard(tree) == heard.as_ref() {
            return false;
        }
        let strip = tree.get_mut::<FileStrip>(self.id);
        let strip = strip.expect("this widget is the strip");
        (strip.heard, strip.shaped) = (heard, None);
        true
    }

    /// What it shows.
    pub fn heard<'a>(&self, tree: &'a Tree) -> Option<&'a Heard> {
        let strip = tree.get::<FileStrip>(self.id);
        strip.expect("this widget is the strip").heard.as_ref()
    }

    /// The words of each row as they are drawn: the name, the length, and the two lines.
    #[cfg(test)]
    pub fn words_fit(&self, tree: &Tree) -> bool {
        let strip = tree.get::<FileStrip>(self.id).unwrap();
        let shaped = strip.shaped.as_ref().expect("a file is chosen");
        let room = shaped.width - 2.0 * INSET + 0.5;
        let length = shaped
            .length
            .as_ref()
            .map_or(0.0, |length| length.width() + NAME_GAP);
        let lines = [&shaped.tempo, &shaped.returns];
        if shaped.key.cut.is_some() || shaped.key.layout.height() > 2.0 * WORDS_ROW + 1.0 {
            return false;
        }
        shaped.name.layout.width() + length <= room
            && lines.iter().all(|line| line.layout.width() <= room)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn silence_has_a_picture_of_nothing() {
        let picture = picture(&[0.0; 1_000], None);
        assert_eq!(picture.len(), MOST_PAIRS);
        assert!(picture.iter().all(|pair| *pair == [0.0, 0.0]));
        assert!(bars(&picture, 60).iter().all(|loudness| *loudness == 0.0));
    }

    #[test]
    fn one_loud_sample_in_a_long_file_still_shows() {
        let mut left = vec![0.1; 1_000_000];
        left[777_777] = -0.9;
        let picture = picture(&left, None);
        assert_eq!(picture.iter().filter(|[low, _]| *low == -0.9).count(), 1);
        for count in [1, 40, 120] {
            let loud = bars(&picture, count).into_iter().filter(|bar| *bar == 0.9);
            assert_eq!(loud.count(), 1, "{count}");
        }
    }

    #[test]
    fn a_short_file_has_a_pair_for_each_sample_and_fills_every_bar() {
        let picture = picture(&[0.5, -0.25, 1.0], None);
        assert_eq!(*picture, [[0.0, 0.5], [-0.25, 0.0], [0.0, 1.0]]);
        assert_eq!(bars(&picture, 6), [0.5, 0.5, 0.25, 0.25, 1.0, 1.0]);
    }

    #[test]
    fn both_sides_are_in_it() {
        let picture = picture(&[0.2; 512], Some(&[-0.7; 512]));
        assert!(picture.iter().all(|pair| *pair == [-0.7, 0.2]));
    }

    #[test]
    fn the_longest_file_has_no_more_pairs_than_any_other() {
        let left = vec![0.25; fq_media::MOST_FRAMES];
        // Two sides of their own, so that neither is already at hand.
        let right = left.clone();
        let started = std::time::Instant::now();
        let picture = picture(&left, Some(&right));
        eprintln!("picture of the longest file: {:?}", started.elapsed());
        assert_eq!(picture.len(), MOST_PAIRS);
    }
}
