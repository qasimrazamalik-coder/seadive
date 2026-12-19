//! Set-of-marks: numbered boxes drawn over accessible controls so the model can
//! write `click #7` instead of guessing pixels. Pixel guesses are where most
//! computer-use mistakes come from.

use image::{Rgba, RgbaImage};

use crate::desk::Element;

const PALETTE: [[u8; 3]; 6] =
    [[230, 25, 75], [0, 130, 200], [245, 130, 48], [145, 30, 180], [60, 180, 75], [240, 50, 230]];

/// 3x5 bitmap digits.
const DIGITS: [[u8; 5]; 10] = [
    [0b111, 0b101, 0b101, 0b101, 0b111],
    [0b010, 0b110, 0b010, 0b010, 0b111],
    [0b111, 0b001, 0b111, 0b100, 0b111],
    [0b111, 0b001, 0b111, 0b001, 0b111],
    [0b101, 0b101, 0b111, 0b001, 0b001],
    [0b111, 0b100, 0b111, 0b001, 0b111],
    [0b111, 0b100, 0b111, 0b101, 0b111],
    [0b111, 0b001, 0b010, 0b010, 0b010],
    [0b111, 0b101, 0b111, 0b101, 0b111],
    [0b111, 0b101, 0b111, 0b001, 0b111],
];

fn put(img: &mut RgbaImage, x: i32, y: i32, c: [u8; 3]) {
    if x >= 0 && y >= 0 && (x as u32) < img.width() && (y as u32) < img.height() {
        img.put_pixel(x as u32, y as u32, Rgba([c[0], c[1], c[2], 255]));
    }
}

fn rect_outline(img: &mut RgbaImage, x: i32, y: i32, w: i32, h: i32, c: [u8; 3]) {
    for t in 0..2 {
        for i in x..x + w {
            put(img, i, y + t, c);
            put(img, i, y + h - 1 - t, c);
        }
        for j in y..y + h {
            put(img, x + t, j, c);
            put(img, x + w - 1 - t, j, c);
        }
    }
}

fn label(img: &mut RgbaImage, x: i32, y: i32, n: usize, c: [u8; 3]) {
    let s = n.to_string();
    let scale = 2;
    let (cw, chh) = (3 * scale + scale, 5 * scale);
    let w = s.len() as i32 * cw + scale + 2;
    let h = chh + 4;
    let (lx, ly) = (x, (y - h).max(0));
    for j in ly..ly + h {
        for i in lx..lx + w {
            put(img, i, j, c);
        }
    }
    for (k, ch) in s.bytes().enumerate() {
        let d = DIGITS[(ch - b'0') as usize];
        for (row, bits) in d.iter().enumerate() {
            for col in 0..3 {
                if bits & (0b100 >> col) != 0 {
                    for dy in 0..scale {
                        for dx in 0..scale {
                            put(
                                img,
                                lx + 2 + k as i32 * cw + col * scale + dx,
                                ly + 2 + row as i32 * scale + dy,
                                [255, 255, 255],
                            );
                        }
                    }
                }
            }
        }
    }
}

/// Draws elements given in physical pixels onto an image shown at `1/scale`.
pub fn draw(img: &mut RgbaImage, elements: &[Element], origin: (i32, i32), scale: f32) {
    for e in elements {
        let c = PALETTE[e.id % PALETTE.len()];
        let x = ((e.x - origin.0) as f32 / scale).round() as i32;
        let y = ((e.y - origin.1) as f32 / scale).round() as i32;
        let w = (e.w as f32 / scale).round().max(4.0) as i32;
        let h = (e.h as f32 / scale).round().max(4.0) as i32;
        rect_outline(img, x, y, w, h, c);
        label(img, x, y, e.id, c);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn draws_inside_bounds_without_panicking() {
        let mut img = RgbaImage::from_pixel(200, 100, Rgba([255, 255, 255, 255]));
        let els = vec![
            Element { id: 12, role: "button".into(), name: "OK".into(), x: 20, y: 40, w: 60, h: 30, enabled: true },
            Element { id: 3, role: "edit".into(), name: "".into(), x: 180, y: 90, w: 400, h: 40, enabled: true },
        ];
        draw(&mut img, &els, (0, 0), 1.0);
        assert_ne!(img.get_pixel(20, 40).0, [255, 255, 255, 255]);
    }
}
