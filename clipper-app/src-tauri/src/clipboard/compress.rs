//! Shrinks images before they are sent: Retina screenshots are scaled down and
//! re-encoded as JPEG. Images with real transparency stay PNG (only scaled), so
//! window screenshots keep their shadow.

use std::io::Cursor;

use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;
use image::{DynamicImage, ImageFormat};
use serde::{Deserialize, Serialize};

use super::content::{ImageData, MIME_JPEG, MIME_PNG};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ImageCompression {
    /// Send images exactly as copied.
    Off,
    /// Longest side up to 2048 px, JPEG quality 85: text stays sharp.
    #[default]
    Balanced,
    /// Longest side up to 1440 px, JPEG quality 72: smallest files.
    Strong,
}

#[derive(Debug, Clone, Copy)]
struct Params {
    max_side: u32,
    quality: u8,
    /// Images at or below this size are sent as they are.
    min_bytes: usize,
}

impl ImageCompression {
    fn params(self) -> Option<Params> {
        match self {
            ImageCompression::Off => None,
            ImageCompression::Balanced => Some(Params {
                max_side: 2048,
                quality: 85,
                min_bytes: 400 * 1024,
            }),
            ImageCompression::Strong => Some(Params {
                max_side: 1440,
                quality: 72,
                min_bytes: 150 * 1024,
            }),
        }
    }
}

/// Decoding needs width × height × 4 bytes; skip anything bigger than ~200 MB of pixels.
const MAX_PIXELS: u64 = 50_000_000;

/// Returns a smaller version of the image, or None to send the original
/// (compression off, image already small, or nothing gained).
pub fn compress(img: &ImageData, level: ImageCompression) -> Option<ImageData> {
    let params = level.params()?;
    if img.bytes.len() <= params.min_bytes
        || u64::from(img.width) * u64::from(img.height) > MAX_PIXELS
    {
        return None;
    }
    let decoded = image::load_from_memory(&img.bytes).ok()?;
    let scaled = if decoded.width().max(decoded.height()) > params.max_side {
        decoded.resize(params.max_side, params.max_side, FilterType::CatmullRom)
    } else {
        decoded
    };

    let (mime, bytes) = if has_transparency(&scaled) {
        let mut out = Vec::new();
        scaled
            .write_to(&mut Cursor::new(&mut out), ImageFormat::Png)
            .ok()?;
        (MIME_PNG, out)
    } else {
        let rgb = scaled.to_rgb8();
        let mut out = Vec::new();
        JpegEncoder::new_with_quality(&mut out, params.quality)
            .encode_image(&rgb)
            .ok()?;
        (MIME_JPEG, out)
    };

    // Not worth a lossy copy unless it is clearly smaller.
    if bytes.len() as f64 > img.bytes.len() as f64 * 0.9 {
        return None;
    }
    Some(ImageData {
        mime: mime.to_string(),
        bytes,
        width: scaled.width(),
        height: scaled.height(),
    })
}

fn has_transparency(img: &DynamicImage) -> bool {
    img.color().has_alpha() && img.to_rgba8().pixels().any(|p| p.0[3] != 255)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgba, RgbaImage};

    fn png(width: u32, height: u32, alpha: u8) -> ImageData {
        // Busy pattern so PNG does not compress it to nothing.
        let img = RgbaImage::from_fn(width, height, |x, y| {
            let v = ((x * 7 + y * 13) ^ (x * y)) as u8;
            Rgba([v, v.wrapping_mul(3), v.wrapping_add(90), alpha])
        });
        let mut bytes = Vec::new();
        DynamicImage::ImageRgba8(img)
            .write_to(&mut Cursor::new(&mut bytes), ImageFormat::Png)
            .unwrap();
        ImageData::from_encoded(bytes).unwrap()
    }

    #[test]
    fn retina_screenshot_becomes_smaller_jpeg() {
        let original = png(3000, 1800, 255);
        let small = compress(&original, ImageCompression::Balanced).unwrap();
        assert_eq!(small.mime, MIME_JPEG);
        assert_eq!((small.width, small.height), (2048, 1229));
        assert!(small.bytes.len() < original.bytes.len());
        // Header parsing agrees with the encoder.
        let parsed = ImageData::from_encoded(small.bytes.clone()).unwrap();
        assert_eq!((parsed.width, parsed.height), (small.width, small.height));
    }

    #[test]
    fn transparent_image_stays_png() {
        let original = png(2400, 1600, 128);
        let small = compress(&original, ImageCompression::Strong).unwrap();
        assert_eq!(small.mime, MIME_PNG);
        assert_eq!(small.width, 1440);
    }

    #[test]
    fn small_or_disabled_is_untouched() {
        let tiny = png(64, 64, 255);
        assert!(compress(&tiny, ImageCompression::Strong).is_none());
        let big = png(3000, 1800, 255);
        assert!(compress(&big, ImageCompression::Off).is_none());
    }

    #[test]
    fn setting_parses_from_json() {
        let level: ImageCompression = serde_json::from_str("\"strong\"").unwrap();
        assert_eq!(level, ImageCompression::Strong);
    }
}
