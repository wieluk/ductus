//! Where the lines of text are on a scanned page: PP-OCR's detection model and what turns the map
//! it draws into boxes (Differentiable Binarization).

use crate::builtin::err;
use ort::session::Session;
use std::path::Path;
use tiny_skia::Pixmap;

/// A line of print in a picture, in pixels. Scans are rarely straight: at `x` its upper edge is
/// at `y`, and it goes on by `slope` for each pixel to the right.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PrintLine {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub slope: f32,
}

impl PrintLine {
    /// The upright box around it: x, y, width, height.
    pub fn bounds(&self) -> (f32, f32, f32, f32) {
        let drop = self.slope * self.width;
        (
            self.x,
            self.y + drop.min(0.0),
            self.width,
            self.height + drop.abs(),
        )
    }

    /// The line on its own, straightened, on white.
    pub(crate) fn cut(&self, page: &Pixmap) -> Option<Pixmap> {
        let mut out = Pixmap::new(self.width.ceil() as u32, self.height.ceil() as u32)?;
        out.fill(tiny_skia::Color::WHITE);
        let at = tiny_skia::Transform::from_row(
            1.0,
            -self.slope,
            0.0,
            1.0,
            -self.x,
            self.slope * self.x - self.y,
        );
        let paint = tiny_skia::PixmapPaint {
            quality: tiny_skia::FilterQuality::Bilinear,
            ..Default::default()
        };
        out.draw_pixmap(0, 0, page.as_ref(), &paint, at, None);
        Some(out)
    }
}

// From the model's inference.yml.
const MEAN: [f32; 3] = [0.485, 0.456, 0.406];
const STD: [f32; 3] = [0.229, 0.224, 0.225];
const THRESHOLD: f32 = 0.2;
const BOX_THRESHOLD: f32 = 0.4;
/// Text is drawn smaller than it is: boxes grow by their area times this over their outline.
const GROW: f32 = 1.4;
/// The longer side of what the model sees; small print is lost much below this.
const LONG_SIDE: f32 = 1472.0;
/// Sides are multiples of this.
const STEP: u32 = 32;
/// More lines than any page has: noise.
const MOST: usize = 1000;

pub struct Detector {
    session: Session,
}

impl Detector {
    pub fn load(model: &Path) -> Result<Self, String> {
        Ok(Self {
            session: crate::runtime::session(model)?,
        })
    }

    /// The lines of text on `page`, from top to bottom.
    pub fn lines(&mut self, page: &Pixmap) -> Result<Vec<PrintLine>, String> {
        let (w, h) = (page.width(), page.height());
        let scale = LONG_SIDE / w.max(h) as f32;
        let side = |v: u32| ((v as f32 * scale / STEP as f32).round() as u32).max(1) * STEP;
        let (sw, sh) = (side(w), side(h));
        let small = scaled(page, sw, sh)?;
        let size = (sw * sh) as usize;
        let mut data = vec![0.0f32; 3 * size];
        for (i, p) in small.pixels().iter().enumerate() {
            // The model was trained on blue, green, red.
            for (channel, value) in [p.blue(), p.green(), p.red()].into_iter().enumerate() {
                data[channel * size + i] =
                    (f32::from(value) / 255.0 - MEAN[channel]) / STD[channel];
            }
        }
        let input =
            ndarray::Array4::from_shape_vec((1, 3, sh as usize, sw as usize), data).map_err(err)?;
        let input = ort::value::Tensor::from_array(input).map_err(err)?;
        let outputs = self.session.run(ort::inputs![input]).map_err(err)?;
        let map = outputs[0].try_extract_array::<f32>().map_err(err)?;
        let map: Vec<f32> = map.iter().copied().collect();
        if map.len() != size {
            return Err("unexpected output shape".into());
        }
        let (fx, fy) = (w as f32 / sw as f32, h as f32 / sh as f32);
        let mut lines: Vec<PrintLine> = find(&map, sw as usize)
            .into_iter()
            .map(|l| PrintLine {
                x: l.x * fx,
                y: l.y * fy,
                width: l.width * fx,
                height: l.height * fy,
                slope: l.slope * fy / fx,
            })
            .collect();
        lines.sort_by(|a, b| a.y.total_cmp(&b.y));
        Ok(lines)
    }
}

/// The page on white at another size.
fn scaled(page: &Pixmap, w: u32, h: u32) -> Result<Pixmap, String> {
    let mut out = Pixmap::new(w, h).ok_or("empty image")?;
    out.fill(tiny_skia::Color::WHITE);
    let at = tiny_skia::Transform::from_scale(
        w as f32 / page.width() as f32,
        h as f32 / page.height() as f32,
    );
    let paint = tiny_skia::PixmapPaint {
        quality: tiny_skia::FilterQuality::Bilinear,
        ..Default::default()
    };
    out.draw_pixmap(0, 0, page.as_ref(), &paint, at, None);
    Ok(out)
}

/// A patch of text in the model's map.
struct Patch {
    pixels: Vec<(f32, f32)>,
    width: f32,
    /// Only what is much wider than high tells how the page is tilted.
    slope: Option<f32>,
}

impl Patch {
    fn new(pixels: Vec<(f32, f32)>) -> Self {
        let span = |of: fn(&(f32, f32)) -> f32| {
            let (low, high) = pixels
                .iter()
                .map(of)
                .fold((f32::MAX, f32::MIN), |(a, b), v| (a.min(v), b.max(v)));
            high - low + 1.0
        };
        let (width, height) = (span(|p| p.0), span(|p| p.1));
        let n = pixels.len() as f32;
        let mean = |of: fn(&(f32, f32)) -> f32| pixels.iter().map(of).sum::<f32>() / n;
        let (mx, my) = (mean(|p| p.0), mean(|p| p.1));
        // The straight line that fits best.
        let (mut xy, mut xx) = (0.0, 0.0);
        for (x, y) in &pixels {
            xy += (x - mx) * (y - my);
            xx += (x - mx) * (x - mx);
        }
        let slope = (width > 4.0 * height && xx > 0.0).then(|| xy / xx);
        Self {
            pixels,
            width,
            slope,
        }
    }

    fn line(&self, slope: f32) -> PrintLine {
        let mut x0 = f32::MAX;
        let (mut top, mut bottom) = (f32::MAX, f32::MIN);
        for (x, y) in &self.pixels {
            x0 = x0.min(*x);
            top = top.min(y - slope * x);
            bottom = bottom.max(y - slope * x + 1.0);
        }
        let height = bottom - top;
        let grow = self.width * height * GROW / (2.0 * (self.width + height));
        let x = (x0 - grow).max(0.0);
        PrintLine {
            x,
            y: top + slope * x - grow,
            width: x0 + self.width + grow - x,
            height: height + 2.0 * grow,
            slope,
        }
    }
}

/// The lines in a map of how likely each pixel is text, `width` wide.
fn find(map: &[f32], width: usize) -> Vec<PrintLine> {
    let mut seen = vec![false; map.len()];
    let mut patches = Vec::new();
    let mut left = Vec::new();
    for start in 0..map.len() {
        if seen[start] || map[start] <= THRESHOLD {
            continue;
        }
        seen[start] = true;
        left.push(start);
        let mut pixels = Vec::new();
        let mut sum = 0.0f32;
        while let Some(i) = left.pop() {
            let (x, y) = (i % width, i / width);
            sum += map[i];
            pixels.push((x as f32, y as f32));
            for ny in y.saturating_sub(1)..=y + 1 {
                for nx in x.saturating_sub(1)..=(x + 1).min(width - 1) {
                    let n = ny * width + nx;
                    if n < map.len() && !seen[n] && map[n] > THRESHOLD {
                        seen[n] = true;
                        left.push(n);
                    }
                }
            }
        }
        // Specks and doubtful patches.
        if pixels.len() >= 12 && sum / pixels.len() as f32 >= BOX_THRESHOLD {
            patches.push(Patch::new(pixels));
            if patches.len() == MOST {
                break;
            }
        }
    }
    let mut slopes: Vec<f32> = patches.iter().filter_map(|p| p.slope).collect();
    slopes.sort_by(f32::total_cmp);
    let page = slopes.get(slopes.len() / 2).copied().unwrap_or(0.0);
    patches
        .iter()
        .map(|p| p.line(p.slope.unwrap_or(page)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patches_become_lines_that_reach_around_the_text() {
        // Two lines, a faint patch and a speck.
        let (w, h) = (100, 60);
        let mut map = vec![0.0; w * h];
        let mut fill = |x: usize, y: usize, fw: usize, fh: usize, value: f32| {
            for row in y..y + fh {
                map[row * w + x..row * w + x + fw].fill(value);
            }
        };
        fill(10, 10, 60, 6, 0.9);
        fill(10, 30, 40, 6, 0.8);
        fill(80, 10, 10, 10, 0.3);
        fill(80, 50, 2, 2, 0.9);
        let found = find(&map, w);
        assert_eq!(found.len(), 2);
        let (x, y, width, height) = found[0].bounds();
        assert!(x < 10.0 && y < 10.0 && x + width > 70.0 && y + height > 16.0);
        // Not into the next line.
        assert!(y + height < 26.0);
        assert_eq!(found[0].slope, 0.0);
    }

    #[test]
    fn a_tilted_line_is_cut_out_straight() {
        let (w, h) = (300usize, 60usize);
        let mut map = vec![0.0; w * h];
        let mut page = Pixmap::new(w as u32, h as u32).unwrap();
        page.fill(tiny_skia::Color::WHITE);
        let ink = tiny_skia::PremultipliedColorU8::from_rgba(0, 0, 0, 255).unwrap();
        for x in 20..280 {
            // Down by one pixel in twenty.
            for y in 10 + x / 20..18 + x / 20 {
                map[y * w + x] = 0.9;
                page.pixels_mut()[y * w + x] = ink;
            }
        }
        let [line] = find(&map, w)[..] else {
            panic!("one line")
        };
        assert!((line.slope - 0.05).abs() < 0.005, "{line:?}");
        let cut = line.cut(&page).unwrap();
        let (_, _, wide, high) = crate::image::ink_bounds(&cut, 160).unwrap();
        assert!(wide > 255 && high < 11, "{wide} x {high}");
        assert!(line.bounds().3 > line.height + 12.0);
    }
}
