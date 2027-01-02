//! Keeps drawn glyphs in GPU textures, so each one is only drawn once.

use std::collections::HashMap;

use swash::{
    FontRef,
    scale::{Render, ScaleContext, Scaler, Source, StrikeWith, image::Content},
    zeno::{Angle, Transform, Vector},
};

use crate::{
    image::Image,
    scene::Rect,
    text::{Glyph, GlyphRun},
};

/// Horizontal positions per pixel. More gives smoother spacing and uses more
/// of the atlas.
const SUBPIXELS: f32 = 4.0;

/// One of the two textures. Ordinary glyphs need one byte per pixel, and
/// emoji need four.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SheetKind {
    Mask,
    Color,
}

/// A texture has no room for another glyph.
#[derive(Debug)]
pub struct Full(pub SheetKind);

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Key {
    font: u64,
    size: u32,
    glyph: u16,
    subpixel: u8,
}

/// What is known about a glyph.
#[derive(Clone, Copy)]
enum Entry {
    /// There is no image. It may be a space, or too big to store.
    Blank,
    /// It has not been on screen yet. This is where its image would be,
    /// relative to the glyph's whole-pixel position.
    Unseen(Rect),
    Stored(Slot),
}

/// Where a glyph is stored, and where to draw it.
#[derive(Clone, Copy)]
pub struct Slot {
    pub sheet: SheetKind,
    /// Position in the texture.
    pub uv: [u32; 2],
    pub size: [u32; 2],
    /// Offset from the glyph's whole-pixel position to its image.
    offset: [f32; 2],
}

impl Slot {
    /// Where the image goes, relative to the glyph's whole-pixel position.
    fn area(&self) -> Rect {
        let [x, y] = self.offset;
        Rect::new(x, y, self.size[0] as f32, self.size[1] as f32)
    }
}

/// One texture, filled in rows of similar height.
struct Sheet {
    label: &'static str,
    format: wgpu::TextureFormat,
    bytes_per_pixel: u32,
    size: u32,
    max_size: u32,
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    shelves: Vec<Shelf>,
    /// Top of the unused area below the last shelf.
    next_y: u32,
}

struct Shelf {
    y: u32,
    height: u32,
    next_x: u32,
}

impl Sheet {
    fn new(
        device: &wgpu::Device,
        label: &'static str,
        format: wgpu::TextureFormat,
        size: u32,
        max_size: u32,
    ) -> Self {
        let max_size = max_size.min(device.limits().max_texture_dimension_2d);
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width: size,
                height: size,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        Self {
            label,
            format,
            bytes_per_pixel: format.block_copy_size(None).unwrap_or(4),
            size,
            max_size,
            view: texture.create_view(&Default::default()),
            texture,
            shelves: Vec::new(),
            next_y: 0,
        }
    }

    /// Empties the sheet, doubling its size if that is allowed.
    fn reset(&mut self, device: &wgpu::Device) {
        if self.size < self.max_size {
            let size = self.size * 2;
            *self = Self::new(device, self.label, self.format, size, self.max_size);
        } else {
            self.shelves.clear();
            self.next_y = 0;
        }
    }

    /// Whether an image fits in this sheet at its largest, when empty.
    fn could_hold(&self, area: Rect) -> bool {
        let limit = self.max_size as f32;
        area.w <= limit && area.h <= limit
    }

    fn allocate(&mut self, width: u32, height: u32) -> Option<[u32; 2]> {
        if width > self.size {
            return None;
        }
        // Rounding heights lets similar glyphs share a shelf.
        let height = height.next_multiple_of(4);
        let size = self.size;
        let fits = |s: &&mut Shelf| {
            s.height >= height && s.height <= height * 2 && s.next_x + width <= size
        };
        if let Some(shelf) = self
            .shelves
            .iter_mut()
            .filter(fits)
            .min_by_key(|s| s.height)
        {
            let x = shelf.next_x;
            shelf.next_x += width;
            return Some([x, shelf.y]);
        }
        if self.next_y + height > self.size {
            return None;
        }
        let y = self.next_y;
        self.next_y += height;
        self.shelves.push(Shelf {
            y,
            height,
            next_x: width,
        });
        Some([0, y])
    }

    fn upload(
        &self,
        queue: &wgpu::Queue,
        [x, y]: [u32; 2],
        [width, height]: [u32; 2],
        data: &[u8],
    ) {
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &self.texture,
                mip_level: 0,
                origin: wgpu::Origin3d { x, y, z: 0 },
                aspect: wgpu::TextureAspect::All,
            },
            data,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(width * self.bytes_per_pixel),
                rows_per_image: None,
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
    }
}

pub struct Atlas {
    device: wgpu::Device,
    queue: wgpu::Queue,
    scaler: ScaleContext,
    slots: HashMap<Key, Entry>,
    /// Where each picture is in the colour sheet.
    images: HashMap<u64, [u32; 2]>,
    masks: Sheet,
    colors: Sheet,
    new_glyphs: u32,
    /// Counts images drawn in memory, including any that did not fit.
    #[cfg(test)]
    images_drawn: u32,
}

impl Atlas {
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        Self {
            scaler: ScaleContext::new(),
            slots: HashMap::new(),
            images: HashMap::new(),
            masks: Sheet::new(
                device,
                "glyph masks",
                wgpu::TextureFormat::R8Unorm,
                1024,
                4096,
            ),
            colors: Sheet::new(
                device,
                "colour glyphs",
                wgpu::TextureFormat::Rgba8UnormSrgb,
                256,
                2048,
            ),
            new_glyphs: 0,
            #[cfg(test)]
            images_drawn: 0,
            device: device.clone(),
            queue: queue.clone(),
        }
    }

    pub fn mask_view(&self) -> &wgpu::TextureView {
        &self.masks.view
    }

    pub fn color_view(&self) -> &wgpu::TextureView {
        &self.colors.view
    }

    /// Returns how many glyphs were drawn since the last call.
    pub fn take_new_glyphs(&mut self) -> u32 {
        std::mem::take(&mut self.new_glyphs)
    }

    /// Forgets the glyphs in one texture and makes more room if possible.
    /// Positions returned earlier are no longer valid.
    /// Also forgets glyphs that have no image, which would otherwise build up.
    pub fn reset(&mut self, kind: SheetKind) {
        self.slots
            .retain(|_, entry| matches!(entry, Entry::Stored(slot) if slot.sheet != kind));
        match kind {
            SheetKind::Mask => self.masks.reset(&self.device),
            SheetKind::Color => {
                self.images.clear();
                self.colors.reset(&self.device);
            }
        }
    }

    pub fn can_grow(&self, kind: SheetKind) -> bool {
        let sheet = match kind {
            SheetKind::Mask => &self.masks,
            SheetKind::Color => &self.colors,
        };
        sheet.size < sheet.max_size
    }

    /// Finds where a picture is in the colour sheet, putting it there first if needed.
    pub fn image(&mut self, image: &Image) -> Result<[u32; 2], Full> {
        if let Some(at) = self.images.get(&image.id) {
            return Ok(*at);
        }
        let (width, height) = (image.width, image.height);
        let full = Full(SheetKind::Color);
        let at = self.colors.allocate(width, height).ok_or(full)?;
        self.colors
            .upload(&self.queue, at, [width, height], &image.rgba);
        self.images.insert(image.id, at);
        Ok(at)
    }

    /// Finds a glyph, drawing it first if needed. `x` and `y` are its position
    /// in display pixels. Also returns the area its image covers, or `None` if
    /// nothing would show inside `clip`. Glyphs that do not show take no room.
    pub fn glyph(
        &mut self,
        run: &GlyphRun,
        glyph: Glyph,
        scale: f32,
        [x, y]: [f32; 2],
        clip: Rect,
    ) -> Result<Option<(Slot, Rect)>, Full> {
        // Snap to the nearest subpixel step across, and to whole pixels
        // vertically so that baselines stay sharp.
        let x = (x * SUBPIXELS).round() / SUBPIXELS;
        let subpixel = x - x.floor();
        let key = Key {
            font: run.font_key,
            size: (run.size * scale).to_bits(),
            glyph: glyph.id,
            subpixel: (subpixel * SUBPIXELS) as u8,
        };
        let size = run.size * scale;
        let shows = |area: Rect| {
            let area = Rect::new(x.floor() + area.x, y.round() + area.y, area.w, area.h);
            (!area.intersect(clip).is_empty()).then_some(area)
        };
        let mut entry = match self.slots.get(&key) {
            Some(entry) => *entry,
            None => {
                let entry = self.measure(run, glyph.id, size, subpixel);
                self.slots.insert(key, entry);
                entry
            }
        };
        if let Entry::Unseen(area) = entry
            && shows(area).is_some()
        {
            entry = match self.draw(run, glyph.id, size, subpixel)? {
                Some(slot) => Entry::Stored(slot),
                None => Entry::Blank,
            };
            self.slots.insert(key, entry);
        }
        let Entry::Stored(slot) = entry else {
            return Ok(None);
        };
        Ok(shows(slot.area()).map(|area| (slot, area)))
    }

    fn measure(&mut self, run: &GlyphRun, glyph: u16, size: f32, subpixel: f32) -> Entry {
        let Some((kind, area)) = measure(&mut self.scaler, run, glyph, size, subpixel) else {
            return Entry::Blank;
        };
        let sheet = match kind {
            SheetKind::Mask => &self.masks,
            SheetKind::Color => &self.colors,
        };
        // An image takes memory before it reaches a sheet, so check first.
        if sheet.could_hold(area) {
            Entry::Unseen(area)
        } else {
            Entry::Blank
        }
    }

    fn draw(
        &mut self,
        run: &GlyphRun,
        glyph: u16,
        size: f32,
        subpixel: f32,
    ) -> Result<Option<Slot>, Full> {
        let Some(mut scaler) = scaler(&mut self.scaler, run, size) else {
            return Ok(None);
        };
        let image = Render::new(&[
            Source::ColorOutline(0),
            Source::ColorBitmap(StrikeWith::BestFit),
            Source::Outline,
        ])
        .offset(Vector::new(subpixel, 0.0))
        .embolden(extra_weight(run, size))
        .transform(skew(run))
        .render(&mut scaler, glyph);
        let Some(mut image) = image else {
            return Ok(None);
        };
        #[cfg(test)]
        {
            self.images_drawn += 1;
        }

        let place = image.placement;
        if place.width == 0 || place.height == 0 {
            return Ok(None);
        }
        if matches!(image.source, Source::ColorOutline(_)) {
            separate_opacity(&mut image.data);
        }
        let (kind, sheet) = match image.content {
            Content::Color => (SheetKind::Color, &mut self.colors),
            Content::Mask | Content::SubpixelMask => (SheetKind::Mask, &mut self.masks),
        };
        let extent = [place.width, place.height];
        let uv = sheet
            .allocate(place.width, place.height)
            .ok_or(Full(kind))?;
        sheet.upload(&self.queue, uv, extent, &image.data);
        self.new_glyphs += 1;
        Ok(Some(Slot {
            sheet: kind,
            uv,
            size: extent,
            offset: [place.left as f32, -place.top as f32],
        }))
    }
}

fn scaler<'a>(context: &'a mut ScaleContext, run: &'a GlyphRun, size: f32) -> Option<Scaler<'a>> {
    let font = FontRef::from_index(run.font.data.as_ref(), run.font.index as usize)?;
    let builder = context.builder_with_id(font, [run.font_key, 0]);
    Some(builder.size(size).normalized_coords(&run.coords).build())
}

fn extra_weight(run: &GlyphRun, size: f32) -> f32 {
    if run.embolden { size / 48.0 } else { 0.0 }
}

fn skew(run: &GlyphRun) -> Option<Transform> {
    run.skew
        .map(|degrees| Transform::skew(Angle::from_degrees(degrees), Angle::ZERO))
}

/// Finds where a glyph's image will be, relative to the glyph's whole-pixel
/// position, without drawing it. This matches the rounding `swash` does.
/// Tries the kinds of image in the same order as `Atlas::draw`.
fn measure(
    context: &mut ScaleContext,
    run: &GlyphRun,
    glyph: u16,
    size: f32,
    subpixel: f32,
) -> Option<(SheetKind, Rect)> {
    let mut outline = scaler(context, run, size)?.scale_color_outline(glyph);
    let mut kind = SheetKind::Color;
    if outline.is_none() {
        if let Some(area) = measure_bitmap(context, run, glyph, size) {
            return Some((kind, area));
        }
        kind = SheetKind::Mask;
        outline = scaler(context, run, size)?.scale_outline(glyph);
        if let Some(outline) = &mut outline
            && run.embolden
        {
            let extra = extra_weight(run, size);
            outline.embolden(extra, extra);
        }
    }
    let mut outline = outline.filter(|outline| !outline.points().is_empty())?;
    if let Some(skew) = skew(run) {
        outline.transform(&skew);
    }
    // Fonts measure upwards from the baseline, and the screen downwards.
    let bounds = outline.bounds();
    let left = (bounds.min.x + subpixel).floor();
    let area = if kind == SheetKind::Color {
        // `swash` sizes these without regard to where in a pixel they start.
        let width = bounds.width().ceil();
        let height = bounds.height().ceil();
        Rect::new(left, -(bounds.min.y.ceil() + height), width, height)
    } else {
        let right = (bounds.max.x + subpixel).ceil();
        let [top, bottom] = [-bounds.max.y.ceil(), -bounds.min.y.floor()];
        Rect::new(left, top, right - left, bottom - top)
    };
    Some((kind, area))
}

/// Measures an emoji stored as a picture. `swash` only gives the size of a
/// picture after decoding it, so this decodes it at the size in the font, which
/// is never large, and then does the same rounding as `swash`.
fn measure_bitmap(
    context: &mut ScaleContext,
    run: &GlyphRun,
    glyph: u16,
    size: f32,
) -> Option<Rect> {
    if !scaler(context, run, size)?.has_color_bitmaps() {
        return None;
    }
    let font = FontRef::from_index(run.font.data.as_ref(), run.font.index as usize)?;
    let strikes = font.color_strikes();
    let stored_size = f32::from(strikes.find_by_nearest_ppem(size as u16, glyph)?.ppem());
    let place = scaler(context, run, stored_size)?
        .scale_color_bitmap(glyph, StrikeWith::BestFit)?
        .placement;
    let scale = size / stored_size;
    let [left, top] = [place.left, place.top].map(|v| (v as f32 * scale).trunc());
    let [width, height] = [place.width, place.height].map(|v| (v as f32 * scale).trunc());
    Some(Rect::new(left, -top, width, height))
}

/// Undoes the multiplication of colour by opacity that `swash` does for emoji
/// drawn as outlines. Emoji stored as pictures do not have it. The shader
/// multiplies both kinds itself, in linear light, which looks right.
fn separate_opacity(pixels: &mut [u8]) {
    for [color @ .., opacity] in pixels.as_chunks_mut::<4>().0 {
        let opacity = u32::from(*opacity);
        for value in color {
            // Without any opacity there is no colour to restore.
            let full = (u32::from(*value) * 255).checked_div(opacity);
            *value = full.unwrap_or(0).min(255) as u8;
        }
    }
}

#[cfg(test)]
mod tests;
