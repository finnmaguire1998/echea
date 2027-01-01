//! Turns strings into positioned glyphs.
//!
//! This part does not need a GPU, so views can measure text while laying out.

use std::{
    borrow::Cow,
    hash::{DefaultHasher, Hash, Hasher},
    sync::Arc,
};

use parley::{
    Affinity, Cursor, FontContext, FontData, FontFamily, FontFamilyName, FontFeature, FontFeatures,
    FontVariation, FontVariations, FontWeight, GenericFamily, Layout, LayoutContext, OverflowWrap,
    PositionedLayoutItem, StyleProperty, setting::Tag,
};

use crate::Rect;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextStyle {
    /// Font size in points.
    pub size: f32,
    /// Thickness from 100 to 900. Regular is 400 and bold is 700.
    pub weight: f32,
}

/// Measured text that is ready to draw. Cloning is cheap, so views should keep
/// layouts and reuse them until the text changes.
#[derive(Clone, Debug)]
pub struct TextLayout(Arc<Shaped>);

#[derive(Debug)]
struct Shaped {
    width: f32,
    height: f32,
    runs: Vec<GlyphRun>,
    layout: Layout<()>,
}

/// Which neighbouring character a caret belongs to. The two sides are in
/// different places where Arabic or Hebrew meets text that runs left to right.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaretSide {
    /// At the end of the previous character.
    Previous,
    /// At the start of the next character.
    Next,
}

/// Glyphs that share a font and size.
#[derive(Debug)]
pub(crate) struct GlyphRun {
    pub font: FontData,
    /// Identifies the font and its variations in the glyph atlas. It is a
    /// 64-bit hash, which makes an accidental match vanishingly unlikely.
    pub font_key: u64,
    pub size: f32,
    pub coords: Vec<i16>,
    pub embolden: bool,
    pub skew: Option<f32>,
    pub glyphs: Vec<Glyph>,
}

/// A glyph and its position on the baseline, relative to the layout.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Glyph {
    pub id: u16,
    pub x: f32,
    pub y: f32,
}

impl TextLayout {
    pub fn width(&self) -> f32 {
        self.0.width
    }

    pub fn height(&self) -> f32 {
        self.0.height
    }

    /// Characters that no installed font can show.
    pub fn missing_glyphs(&self) -> usize {
        let glyphs = self.0.runs.iter().flat_map(|run| &run.glyphs);
        glyphs.filter(|glyph| glyph.id == 0).count()
    }

    /// Where to draw a caret, as a rectangle without width. `offset` counts
    /// UTF-8 bytes. Inside a character, the caret goes to that character's start.
    pub fn caret(&self, offset: usize, side: CaretSide) -> Rect {
        let affinity = match side {
            CaretSide::Previous => Affinity::Upstream,
            CaretSide::Next => Affinity::Downstream,
        };
        let layout = &self.0.layout;
        let area = Cursor::from_byte_index(layout, offset, affinity).geometry(layout, 0.0);
        Rect::new(
            area.x0 as f32,
            area.y0 as f32,
            0.0,
            (area.y1 - area.y0) as f32,
        )
    }

    /// The caret position nearest to a point, in UTF-8 bytes.
    pub fn offset_at(&self, [x, y]: [f32; 2]) -> usize {
        Cursor::from_point(&self.0.layout, x, y).index()
    }

    /// Text made of glyphs chosen by a test.
    #[cfg(test)]
    pub(crate) fn from_run(run: GlyphRun, width: f32, height: f32) -> Self {
        Self(Arc::new(Shaped {
            width,
            height,
            runs: vec![run],
            layout: Layout::default(),
        }))
    }

    pub(crate) fn runs(&self) -> &[GlyphRun] {
        &self.0.runs
    }
}

/// Finds fonts and lays out text. Create one and keep it, because it caches.
#[derive(Default)]
pub struct TextSystem {
    fonts: FontContext,
    layouts: LayoutContext<()>,
}

impl TextSystem {
    /// Lays out text, wrapping it if `max_width` is given.
    pub fn layout(&mut self, text: &str, style: TextStyle, max_width: Option<f32>) -> TextLayout {
        // Rounding is left to the renderer, which knows the display's scale.
        let mut builder = self
            .layouts
            .ranged_builder(&mut self.fonts, text, 1.0, false);
        builder.push_default(StyleProperty::FontFamily(FontFamily::Single(
            FontFamilyName::Generic(GenericFamily::SystemUi),
        )));
        builder.push_default(StyleProperty::FontSize(style.size));
        builder.push_default(StyleProperty::FontWeight(FontWeight::new(style.weight)));
        // Fonts with an optical size axis have wider, sturdier small letters.
        // Fonts without one ignore this.
        let optical_size = [FontVariation::new(Tag::new(b"opsz"), style.size)];
        builder.push_default(StyleProperty::FontVariations(FontVariations::List(
            Cow::Borrowed(&optical_size),
        )));
        // Digits of equal width keep a changing number from moving about.
        let equal_digits = [FontFeature::new(Tag::new(b"tnum"), 1)];
        builder.push_default(StyleProperty::FontFeatures(FontFeatures::List(
            Cow::Borrowed(&equal_digits),
        )));
        // A word wider than the line, such as a web address, is broken rather than cut off.
        builder.push_default(StyleProperty::OverflowWrap(OverflowWrap::Anywhere));
        let mut layout: Layout<()> = builder.build(text);
        layout.break_all_lines(max_width);

        let items = layout.lines().flat_map(|line| line.items());
        let runs = items.filter_map(|item| match item {
            PositionedLayoutItem::GlyphRun(run) => Some(shape_run(&run)),
            PositionedLayoutItem::InlineBox(_) => None,
        });
        TextLayout(Arc::new(Shaped {
            runs: runs.collect(),
            width: layout.width(),
            height: layout.height(),
            layout,
        }))
    }
}

fn shape_run(glyph_run: &parley::GlyphRun<'_, ()>) -> GlyphRun {
    let run = glyph_run.run();
    let font = run.font().clone();
    let coords = run
        .normalized_coords()
        .iter()
        .map(|coord| coord.to_bits())
        .collect::<Vec<i16>>();
    let embolden = run.synthesis().embolden();
    let skew = run.synthesis().skew();

    let mut hasher = DefaultHasher::new();
    (font.data.id(), font.index, &coords, embolden).hash(&mut hasher);
    skew.map(f32::to_bits).hash(&mut hasher);

    GlyphRun {
        font,
        font_key: hasher.finish(),
        size: run.font_size(),
        coords,
        embolden,
        skew,
        glyphs: glyph_run
            .positioned_glyphs()
            .map(|glyph| Glyph {
                // OpenType fonts number their glyphs with 16 bits.
                id: glyph.id as u16,
                x: glyph.x,
                y: glyph.y,
            })
            .collect(),
    }
}
