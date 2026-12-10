//! Shrinks images before they are sent: Retina screenshots are scaled down and
//! re-encoded as JPEG. Images with real transparency stay PNG (only scaled), so
//! window screenshots keep their shadow.

use std::io::Cursor;

use base64::Engine as _;
use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;
use image::{DynamicImage, ImageFormat, RgbImage};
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
const THUMB_MAX_SIDE: u32 = 160;
const THUMB_JPEG_QUALITY: u8 = 72;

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

/// Generates a small JPEG data URL thumbnail for history previews.
pub fn make_thumbnail(img: &ImageData) -> Option<String> {
    if img.bytes.is_empty()
        || img.width == 0
        || img.height == 0
        || u64::from(img.width) * u64::from(img.height) > MAX_PIXELS
    {
        return None;
    }

    let decoded = image::load_from_memory(&img.bytes).ok()?;
    let scaled = if decoded.width().max(decoded.height()) > THUMB_MAX_SIDE {
        decoded.resize(THUMB_MAX_SIDE, THUMB_MAX_SIDE, FilterType::Triangle)
    } else {
        decoded
    };

    let rgb = if scaled.color().has_alpha() {
        let rgba = scaled.to_rgba8();
        let mut rgb = RgbImage::new(rgba.width(), rgba.height());
        for (dst, src) in rgb.pixels_mut().zip(rgba.pixels()) {
            let alpha = u16::from(src.0[3]);
            let inv_alpha = 255 - alpha;
            dst.0 = [
                ((u16::from(src.0[0]) * alpha + 255 * inv_alpha) / 255) as u8,
                ((u16::from(src.0[1]) * alpha + 255 * inv_alpha) / 255) as u8,
                ((u16::from(src.0[2]) * alpha + 255 * inv_alpha) / 255) as u8,
            ];
        }
        rgb
    } else {
        scaled.to_rgb8()
    };

    let mut out = Vec::new();
    JpegEncoder::new_with_quality(&mut out, THUMB_JPEG_QUALITY)
        .encode_image(&rgb)
        .ok()?;
    let b64 = base64::engine::general_purpose::STANDARD.encode(&out);
    Some(format!("data:image/jpeg;base64,{b64}"))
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

    #[test]
    fn thumbnail_produces_small_jpeg_data_url() {
        let original = png(1920, 1080, 255);
        let data_url = make_thumbnail(&original).unwrap();
        let b64 = data_url.strip_prefix("data:image/jpeg;base64,").unwrap();
        assert!(b64.len() < 25_000, "base64 len was {}", b64.len());
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(b64)
            .unwrap();
        let decoded = image::load_from_memory(&bytes).unwrap();
        assert_eq!((decoded.width(), decoded.height()), (160, 90));
    }

    #[test]
    fn thumbnail_flattens_transparency_onto_white() {
        let original = png(64, 64, 0);
        let data_url = make_thumbnail(&original).unwrap();
        let b64 = data_url.strip_prefix("data:image/jpeg;base64,").unwrap();
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(b64)
            .unwrap();
        let decoded = image::load_from_memory(&bytes).unwrap().to_rgb8();
        let pixel = decoded.get_pixel(0, 0);
        assert!(
            pixel.0[0] >= 250 && pixel.0[1] >= 250 && pixel.0[2] >= 250,
            "expected near-white pixel, got {:?}",
            pixel.0
        );
    }
}
