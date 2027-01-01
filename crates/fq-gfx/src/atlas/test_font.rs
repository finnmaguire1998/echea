//! A tiny font made for these tests, because installed fonts differ between
//! machines and few have emoji drawn as outlines.

/// A square as wide and tall as the font size, standing on the baseline.
pub const SQUARE: u16 = 1;
/// The same square as a colour outline, in pure red.
pub const RED_SQUARE: u16 = 2;
/// Nothing to draw, like a space.
pub const SPACE: u16 = 3;
/// A red square stored as a picture, as Apple's emoji are.
pub const PICTURE: u16 = 4;

const GLYPHS: u16 = 5;
const UNITS_PER_EM: u16 = 1000;
/// Width and height of the picture, in its own pixels.
const PICTURE_SIZE: u16 = 20;

/// Builds the font file.
pub fn build() -> Vec<u8> {
    let square = square();
    let end = square.len() as u32;
    let metrics = [[UNITS_PER_EM, 0]; GLYPHS as usize];
    file(&[
        (b"COLR", colour_layers()),
        (b"CPAL", palette()),
        (b"glyf", square),
        (b"head", header()),
        (b"hhea", horizontal_header()),
        (b"hmtx", words(metrics.as_flattened())),
        // Where each glyph starts and ends. Only the square has an outline.
        (b"loca", longs(&[0, 0, end, end, end, end])),
        (b"maxp", limits()),
        (b"sbix", pictures()),
    ])
}

fn words(values: &[u16]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_be_bytes()).collect()
}

fn longs(values: &[u32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_be_bytes()).collect()
}

fn file(tables: &[(&[u8; 4], Vec<u8>)]) -> Vec<u8> {
    let mut out = longs(&[0x0001_0000]);
    out.extend(words(&[tables.len() as u16, 128, 3, 0]));
    let mut offset = out.len() + tables.len() * 16;
    for (tag, data) in tables {
        out.extend(*tag);
        // Nothing here checks the checksum.
        out.extend(longs(&[0, offset as u32, data.len() as u32]));
        offset += data.len().next_multiple_of(4);
    }
    for (_, data) in tables {
        out.extend(data);
        out.resize(out.len().next_multiple_of(4), 0);
    }
    out
}

fn square() -> Vec<u8> {
    let em = UNITS_PER_EM;
    // One contour, its bounds, its last point, and no instructions.
    let mut out = words(&[1, 0, 0, em, em, 3, 0]);
    // Four points on the outline, with 16-bit steps from each to the next.
    out.extend([1; 4]);
    out.extend(words(&[0, 0, em, 0]));
    out.extend(words(&[0, em, 0, em.wrapping_neg()]));
    out
}

fn colour_layers() -> Vec<u8> {
    // Version, one coloured glyph, and where the two lists start.
    let mut out = words(&[0, 1]);
    out.extend(longs(&[14, 20]));
    out.extend(words(&[1]));
    // The glyph, its first layer and layer count. Then the layer's shape and
    // its place in the palette.
    out.extend(words(&[RED_SQUARE, 0, 1]));
    out.extend(words(&[SQUARE, 0]));
    out
}

fn palette() -> Vec<u8> {
    // Version, colours per palette, palettes, colours, and where they start.
    let mut out = words(&[0, 1, 1, 1]);
    out.extend(longs(&[14]));
    out.extend(words(&[0]));
    // Blue, green, red, opacity.
    out.extend([0, 0, 255, 255]);
    out
}

fn header() -> Vec<u8> {
    let mut out = longs(&[0x0001_0000, 0, 0, 0x5F0F_3CF5]);
    out.extend(words(&[0, UNITS_PER_EM]));
    out.extend([0; 16]); // Dates.
    out.extend(words(&[0, 0, UNITS_PER_EM, UNITS_PER_EM]));
    // Style, smallest size, direction, 32-bit glyph positions, format.
    out.extend(words(&[0, 8, 2, 1, 0]));
    out
}

fn horizontal_header() -> Vec<u8> {
    let mut out = longs(&[0x0001_0000]);
    out.extend(words(&[UNITS_PER_EM, 0, 0, UNITS_PER_EM]));
    out.extend(words(&[0; 11]));
    out.extend(words(&[GLYPHS]));
    out
}

fn limits() -> Vec<u8> {
    let mut out = longs(&[0x0001_0000]);
    out.extend(words(&[GLYPHS, 4, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0]));
    out
}

fn pictures() -> Vec<u8> {
    let picture = png();
    // Version, flags, one size, and where it starts.
    let mut out = words(&[1, 1]);
    out.extend(longs(&[1, 12]));
    // That size in pixels, and the pixel density it was designed for.
    out.extend(words(&[PICTURE_SIZE, 72]));
    // Where each glyph starts and ends. Only the last has a picture.
    let start = 4 + (u32::from(GLYPHS) + 1) * 4;
    let end = start + 8 + picture.len() as u32;
    out.extend(longs(&[start, start, start, start, start, end]));
    // Offset from the baseline, and the format.
    out.extend(words(&[0, 0]));
    out.extend(b"png ");
    out.extend(picture);
    out
}

/// A red picture without compression. Checksums are left as zero, because
/// `swash` does not check them.
fn png() -> Vec<u8> {
    let size = u32::from(PICTURE_SIZE);
    let mut header = longs(&[size, size]);
    header.extend([8, 6, 0, 0, 0]); // 8-bit red, green, blue and opacity.
    let mut row = vec![0];
    row.extend([255, 0, 0, 255].repeat(size as usize));
    let pixels = row.repeat(size as usize);
    let len = pixels.len() as u16;
    let mut data = vec![0x78, 0x01, 1];
    data.extend(len.to_le_bytes());
    data.extend((!len).to_le_bytes());
    data.extend(pixels);
    data.extend([0; 4]);

    let mut out = b"\x89PNG\r\n\x1A\n".to_vec();
    for (name, content) in [(b"IHDR", header), (b"IDAT", data), (b"IEND", Vec::new())] {
        out.extend(longs(&[content.len() as u32]));
        out.extend(name);
        out.extend(content);
        out.extend([0; 4]);
    }
    out
}
