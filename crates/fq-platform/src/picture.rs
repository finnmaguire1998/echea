//! Reads and writes pictures with what the system already has. Only macOS does.

/// A picture as dots, row by row from the top left. Each dot is red, green, blue and 255:
/// what was see-through has been laid on white.
#[derive(Clone, PartialEq, Eq)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl std::fmt::Debug for Picture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Picture({} × {})", self.width, self.height)
    }
}

/// The most dots that a picture may have. One with more would fill the memory while it is
/// read.
const MOST_DOTS: u64 = 120_000_000;

/// The size to read a picture of this size at: its shorter side is at most `short`, and its
/// longer side at most `long`, with the same shape. `None` for a picture with no dots or
/// far too many.
pub fn fitted((width, height): (u64, u64), short: u32, long: u32) -> Option<(u32, u32)> {
    if width == 0 || height == 0 || width.checked_mul(height)? > MOST_DOTS {
        return None;
    }
    let (low, high) = (width.min(height), width.max(height));
    let scale = (f64::from(short) / low as f64)
        .min(f64::from(long) / high as f64)
        .min(1.0);
    let scaled = |side: u64| ((side as f64 * scale).round() as u32).max(1);
    Some((scaled(width), scaled(height)))
}

/// Reads a JPEG or PNG, turned the way its file says, and made smaller as [`fitted`] does.
/// `None` if it cannot be read.
#[cfg(not(target_os = "macos"))]
pub fn decode(_: &[u8], _: u32, _: u32) -> Option<Picture> {
    None
}

/// A JPEG of the picture, with nothing in it but the picture.
#[cfg(not(target_os = "macos"))]
pub fn encode_jpeg(_: &Picture) -> Option<Vec<u8>> {
    None
}

#[cfg(target_os = "macos")]
pub(crate) use macos::bitmap;
#[cfg(target_os = "macos")]
pub use macos::{decode, encode_jpeg};

#[cfg(target_os = "macos")]
mod macos {
    use std::ptr;

    use objc2::{ClassType, rc::Retained, runtime::AnyObject};
    use objc2_app_kit::{
        NSBitmapImageFileType, NSBitmapImageRep, NSDeviceRGBColorSpace, NSGraphicsContext, NSImage,
        NSImageCompressionFactor,
    };
    use objc2_foundation::{NSData, NSDictionary, NSNumber, NSPoint, NSRect, NSSize, NSString};

    use super::{Picture, fitted};

    /// An empty bitmap of four bytes a dot, which AppKit keeps.
    pub(crate) fn bitmap(width: u32, height: u32) -> Option<Retained<NSBitmapImageRep>> {
        // SAFETY: A null list of planes asks AppKit to allocate them, and the other
        // arguments describe 8 bits of red, green, blue and alpha in one plane.
        unsafe {
            NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bytesPerRow_bitsPerPixel(
                NSBitmapImageRep::alloc(),
                ptr::null_mut(),
                width as isize,
                height as isize,
                8,
                4,
                true,
                false,
                NSDeviceRGBColorSpace,
                width as isize * 4,
                32,
            )
        }
    }

    pub fn decode(file: &[u8], short: u32, long: u32) -> Option<Picture> {
        // The export thread has no pool of its own.
        objc2::rc::autoreleasepool(|_| read(file, short, long))
    }

    fn read(file: &[u8], short: u32, long: u32) -> Option<Picture> {
        let data = NSData::with_bytes(file);
        let image = NSImage::initWithData(NSImage::alloc(), &data)?;
        // SAFETY: These only ask about the image that was just read.
        let (size, dots) = unsafe {
            let representations = image.representations();
            let first = representations.first()?;
            (image.size(), (first.pixelsWide(), first.pixelsHigh()))
        };
        let (mut wide, mut high) = (u64::try_from(dots.0).ok()?, u64::try_from(dots.1).ok()?);
        // The size of the image is turned the way the file says, and the dots are not.
        if (size.width > size.height) != (wide > high) && wide != high {
            std::mem::swap(&mut wide, &mut high);
        }
        let (width, height) = fitted((wide, high), short, long)?;
        let target = bitmap(width, height)?;
        let length = width as usize * height as usize * 4;
        // SAFETY: The bitmap has `length` bytes, in one plane with no gaps between rows,
        // and nothing else reads them meanwhile. White lies under what is see-through.
        unsafe { ptr::write_bytes(target.bitmapData(), 0xFF, length) };
        // SAFETY: `target` is a bitmap that can be drawn on, and the graphics state is
        // restored before anything else draws on this thread.
        unsafe {
            let context = NSGraphicsContext::graphicsContextWithBitmapImageRep(&target)?;
            NSGraphicsContext::saveGraphicsState_class();
            NSGraphicsContext::setCurrentContext(Some(&context));
            let size = NSSize::new(width.into(), height.into());
            image.drawInRect(NSRect::new(NSPoint::new(0.0, 0.0), size));
            NSGraphicsContext::restoreGraphicsState_class();
        }
        // SAFETY: As above, and drawing has ended.
        let rgba = unsafe { std::slice::from_raw_parts(target.bitmapData(), length) };
        Some(Picture {
            width,
            height,
            rgba: rgba.to_vec(),
        })
    }

    pub fn encode_jpeg(picture: &Picture) -> Option<Vec<u8>> {
        objc2::rc::autoreleasepool(|_| write(picture))
    }

    fn write(picture: &Picture) -> Option<Vec<u8>> {
        let length = picture.width as usize * picture.height as usize * 4;
        if length == 0 || picture.rgba.len() != length {
            return None;
        }
        let bitmap = bitmap(picture.width, picture.height)?;
        // SAFETY: The bitmap has `length` bytes in one plane, as the picture does.
        unsafe { ptr::copy_nonoverlapping(picture.rgba.as_ptr(), bitmap.bitmapData(), length) };
        let quality = NSNumber::new_f64(0.9);
        let quality: Retained<AnyObject> =
            Retained::into_super(Retained::into_super(Retained::into_super(quality)));
        // SAFETY: The key is a constant of AppKit.
        let key: &NSString = unsafe { NSImageCompressionFactor };
        let properties = NSDictionary::from_vec(&[key], vec![quality]);
        // SAFETY: The properties hold only the quality, which is a number.
        let data = unsafe {
            bitmap.representationUsingType_properties(NSBitmapImageFileType::JPEG, &properties)
        }?;
        Some(data.bytes().to_vec())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_large_picture_is_read_smaller_with_the_same_shape() {
        assert_eq!(fitted((4_000, 3_000), 1_400, 4_200), Some((1_867, 1_400)));
        assert_eq!(fitted((3_000, 4_000), 1_400, 4_200), Some((1_400, 1_867)));
        assert_eq!(fitted((800, 600), 1_400, 4_200), Some((800, 600)));
        // Very wide ones are held by their longer side.
        assert_eq!(fitted((20_000, 2_000), 1_400, 4_200), Some((4_200, 420)));
        assert_eq!(fitted((0, 10), 1_400, 4_200), None);
        assert_eq!(fitted((100_000, 100_000), 1_400, 4_200), None);
        assert_eq!(fitted((u64::MAX, 2), 1_400, 4_200), None);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_picture_comes_back_from_a_jpeg_and_a_damaged_one_does_not() {
        let picture = Picture {
            width: 40,
            height: 20,
            rgba: [200, 30, 30, 255].repeat(40 * 20),
        };
        let file = encode_jpeg(&picture).unwrap();
        assert_eq!(file[..3], [0xFF, 0xD8, 0xFF]);
        let back = decode(&file, 10, 100).unwrap();
        assert_eq!((back.width, back.height), (20, 10));
        let dot = &back.rgba[..4];
        assert!(dot[0] > 180 && dot[1] < 60 && dot[3] == 255, "{dot:?}");
        assert_eq!(decode(&file[..20], 10, 100), None);
        assert_eq!(decode(b"not a picture", 10, 100), None);
    }
}
