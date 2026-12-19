//! Frames: change signatures, downscaling for the model, JPEG encoding.

use std::io::Cursor;

use anyhow::Result;
use image::{imageops, GrayImage, RgbaImage};
use xxhash_rust::xxh3::xxh3_64;

/// Grid of tiles used to tell whether the screen changed.
pub const SIG_COLS: u32 = 32;
pub const SIG_ROWS: u32 = 18;

/// A cheap fingerprint of a frame: one hash per tile of a small grey copy.
/// Grey levels are quantised so sensor-free noise such as subpixel
/// antialiasing does not count as a change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Signature(pub Vec<u64>);

impl Signature {
    pub fn of(img: &RgbaImage) -> Self {
        let (sw, sh) = (SIG_COLS * 8, SIG_ROWS * 8);
        let small = fast_resize(img, sw, sh).unwrap_or_else(|| imageops::thumbnail(img, sw, sh));
        let mut grey = GrayImage::new(small.width(), small.height());
        for (x, y, p) in small.enumerate_pixels() {
            let [r, g, b, _] = p.0;
            let l = (r as u32 * 77 + g as u32 * 150 + b as u32 * 29) >> 8;
            grey.put_pixel(x, y, image::Luma([(l as u8) >> 3]));
        }
        let (tw, th) = (grey.width() / SIG_COLS, grey.height() / SIG_ROWS);
        let mut out = Vec::with_capacity((SIG_COLS * SIG_ROWS) as usize);
        let mut buf = Vec::with_capacity((tw * th) as usize);
        for ty in 0..SIG_ROWS {
            for tx in 0..SIG_COLS {
                buf.clear();
                for y in ty * th..(ty + 1) * th {
                    for x in tx * tw..(tx + 1) * tw {
                        buf.push(grey.get_pixel(x, y).0[0]);
                    }
                }
                out.push(xxh3_64(&buf));
            }
        }
        Signature(out)
    }

    /// Share of tiles that differ, 0.0 to 1.0.
    pub fn change(&self, other: &Signature) -> f32 {
        if self.0.len() != other.0.len() || self.0.is_empty() {
            return 1.0;
        }
        let diff = self.0.iter().zip(&other.0).filter(|(a, b)| a != b).count();
        diff as f32 / self.0.len() as f32
    }

    /// Whether the tile under a physical point changed. `w` and `h` are the frame size.
    pub fn changed_at(&self, other: &Signature, x: f32, y: f32, w: u32, h: u32) -> bool {
        if self.0.len() != other.0.len() || w == 0 || h == 0 {
            return true;
        }
        let tx = ((x / w as f32) * SIG_COLS as f32).clamp(0.0, SIG_COLS as f32 - 1.0) as usize;
        let ty = ((y / h as f32) * SIG_ROWS as f32).clamp(0.0, SIG_ROWS as f32 - 1.0) as usize;
        let i = ty * SIG_COLS as usize + tx;
        self.0[i] != other.0[i]
    }
}

/// Shrinks to at most `max_w` wide. Returns the image and physical-per-model scale.
/// SIMD bilinear resize: keeps small text legible at a few milliseconds per frame.
pub fn downscale(img: &RgbaImage, max_w: u32) -> (RgbaImage, f32) {
    if img.width() <= max_w || max_w == 0 {
        return (img.clone(), 1.0);
    }
    let scale = img.width() as f32 / max_w as f32;
    let h = (img.height() as f32 / scale).round().max(1.0) as u32;
    match fast_resize(img, max_w, h) {
        Some(out) => (out, scale),
        None => (imageops::resize(img, max_w, h, imageops::FilterType::Triangle), scale),
    }
}

fn fast_resize(img: &RgbaImage, w: u32, h: u32) -> Option<RgbaImage> {
    use fast_image_resize::images::Image;
    use fast_image_resize::{FilterType, PixelType, ResizeAlg, ResizeOptions, Resizer};
    let src = Image::from_vec_u8(img.width(), img.height(), img.as_raw().clone(), PixelType::U8x4).ok()?;
    let mut dst = Image::new(w, h, PixelType::U8x4);
    let opts = ResizeOptions::new().resize_alg(ResizeAlg::Convolution(FilterType::Bilinear)).use_alpha(false);
    Resizer::new().resize(&src, &mut dst, &opts).ok()?;
    RgbaImage::from_raw(w, h, dst.into_vec())
}

/// JPEG straight from RGBA, with the SIMD encoder.
pub fn to_jpeg(img: &RgbaImage, quality: u8) -> Result<Vec<u8>> {
    let mut out = Vec::with_capacity(256 * 1024);
    let (w, h) = (img.width(), img.height());
    if w <= u16::MAX as u32 && h <= u16::MAX as u32 {
        let enc = jpeg_encoder::Encoder::new(&mut out, quality.clamp(30, 95));
        enc.encode(img.as_raw(), w as u16, h as u16, jpeg_encoder::ColorType::Rgba)
            .map_err(|e| anyhow::anyhow!("jpeg: {e}"))?;
        return Ok(out);
    }
    let rgb = image::DynamicImage::ImageRgba8(img.clone()).to_rgb8();
    let mut cur = Cursor::new(out);
    let enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut cur, quality.clamp(30, 95));
    rgb.write_with_encoder(enc)?;
    Ok(cur.into_inner())
}

pub fn to_png(img: &RgbaImage) -> Result<Vec<u8>> {
    let mut out = Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png)?;
    Ok(out.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identical_frames_do_not_change() {
        let img = RgbaImage::from_pixel(1920, 1080, image::Rgba([30, 40, 50, 255]));
        assert_eq!(Signature::of(&img).change(&Signature::of(&img)), 0.0);
    }

    #[test]
    fn a_new_box_changes_its_tiles_only() {
        let a = RgbaImage::from_pixel(1920, 1080, image::Rgba([255, 255, 255, 255]));
        let mut b = a.clone();
        for y in 100..200 {
            for x in 100..300 {
                b.put_pixel(x, y, image::Rgba([0, 0, 0, 255]));
            }
        }
        let (sa, sb) = (Signature::of(&a), Signature::of(&b));
        let c = sa.change(&sb);
        assert!(c > 0.0 && c < 0.05, "change {c}");
        assert!(sa.changed_at(&sb, 150.0, 150.0, 1920, 1080));
        assert!(!sa.changed_at(&sb, 1500.0, 900.0, 1920, 1080));
    }

    #[test]
    fn jpeg_round_trips() {
        let img = RgbaImage::from_pixel(320, 200, image::Rgba([200, 30, 30, 255]));
        let j = to_jpeg(&img, 70).unwrap();
        let back = image::load_from_memory(&j).unwrap().to_rgba8();
        assert_eq!((back.width(), back.height()), (320, 200));
        let p = back.get_pixel(160, 100).0;
        assert!(p[0] > 170 && p[1] < 70, "{p:?}");
    }

    #[test]
    fn downscale_keeps_aspect() {
        let img = RgbaImage::new(2560, 1440);
        let (out, s) = downscale(&img, 1280);
        assert_eq!((out.width(), out.height()), (1280, 720));
        assert!((s - 2.0).abs() < 1e-6);
    }
}
