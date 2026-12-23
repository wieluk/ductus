//! Dark pages: light and dark swapped with every hue kept. Only what the screen shows changes.

use ductus_core::Rgba;
use kurbo::Rect;
use tiny_skia::Pixmap;

/// What black becomes of 255, so white paper is dark grey rather than black.
const FLOOR: i32 = 38;

/// One premultiplied pixel.
fn flip(px: &mut [u8; 4]) {
    let a = i32::from(px[3]);
    let (r, g, b) = (i32::from(px[0]), i32::from(px[1]), i32::from(px[2]));
    let shift = a - r.max(g).max(b) - r.min(g).min(b);
    for c in &mut px[..3] {
        let swapped = i32::from(*c) + shift;
        *c = ((swapped * (255 - FLOOR) + a * FLOOR + 127) / 255).clamp(0, a) as u8;
    }
}

/// The opposite of `flip`: what it is given comes out as it was, but for the darkest tones.
fn unflip(px: &mut [u8; 4]) {
    let a = i32::from(px[3]);
    let swapped = [px[0], px[1], px[2]]
        .map(|c| ((i32::from(c) * 255 - a * FLOOR) / (255 - FLOOR)).clamp(0, a));
    let shift = a - swapped.iter().max().unwrap_or(&0) - swapped.iter().min().unwrap_or(&0);
    for (c, s) in px.iter_mut().zip(swapped) {
        *c = (s + shift).clamp(0, a) as u8;
    }
}

/// What a colour looks like on a dark page.
pub fn dark_color(color: Rgba) -> Rgba {
    recolored(color, flip)
}

/// What to draw so that darkening gives `color` back.
pub fn kept_color(color: Rgba) -> Rgba {
    recolored(color, unflip)
}

fn recolored(color: Rgba, change: fn(&mut [u8; 4])) -> Rgba {
    let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    let mut px = [byte(color.r), byte(color.g), byte(color.b), 255];
    change(&mut px);
    let [r, g, b, _] = px.map(|v| f32::from(v) / 255.0);
    Rgba {
        r,
        g,
        b,
        a: color.a,
    }
}

fn for_each_pixel(data: &mut [u8], change: fn(&mut [u8; 4])) {
    data.as_chunks_mut().0.iter_mut().for_each(change);
}

pub fn darken(pixmap: &mut Pixmap) {
    for_each_pixel(pixmap.data_mut(), flip);
}

/// Darkens `area`, in whole pixels as sheets are filled.
pub fn darken_area(pixmap: &mut Pixmap, area: Rect) {
    let (width, height) = (pixmap.width() as usize, f64::from(pixmap.height()));
    let clamp = |v: f64, end: f64| v.round().clamp(0.0, end) as usize;
    let (x0, x1) = (clamp(area.x0, width as f64), clamp(area.x1, width as f64));
    let (y0, y1) = (clamp(area.y0, height), clamp(area.y1, height));
    for row in pixmap
        .data_mut()
        .chunks_exact_mut(width * 4)
        .take(y1)
        .skip(y0)
    {
        for_each_pixel(&mut row[x0 * 4..x1.max(x0) * 4], flip);
    }
}

pub(crate) fn undarken(pixmap: &mut Pixmap) {
    for_each_pixel(pixmap.data_mut(), unflip);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn light_and_dark_swap_and_hues_stay() {
        let paper = dark_color(Rgba::rgb(1.0, 1.0, 1.0));
        assert!((0.1..0.2).contains(&paper.r), "{paper:?}");
        assert_eq!(dark_color(Rgba::rgb(0.0, 0.0, 0.0)).r, 1.0);
        let blue = dark_color(Rgba::rgb(0.12, 0.3, 0.82));
        assert!(blue.b > blue.g && blue.g > blue.r, "{blue:?}");
        assert!(blue.b > 0.85, "{blue:?}");
    }

    #[test]
    fn pictures_come_out_as_they_were() {
        for px in [
            [250u8, 120, 60, 255],
            [90, 200, 140, 255],
            [100, 60, 80, 128],
        ] {
            let mut out = px;
            unflip(&mut out);
            flip(&mut out);
            for (a, b) in px.iter().zip(out) {
                assert!(a.abs_diff(b) <= 2, "{px:?} {out:?}");
            }
        }
    }
}
