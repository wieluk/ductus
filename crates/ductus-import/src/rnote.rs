//! Rnote (.rnote): gzipped JSON of the engine's state, in pixels at the document's DPI.

use crate::sheets::{Sheet, assemble};
use crate::{Import, ImportedPage, Pictures, encode_png, plain_markdown, stroke, text_size};
use base64::Engine as _;
use ductus_core::{
    Document, Image, Item, LinePattern, PageBackground, PageKind, PageSettings, PatternStyle, Rgba,
    Stroke, StrokeId, StrokeStyle, TextBox, Tool,
};
use ductus_format::Error;
use ductus_ink::pressure_for;
use kurbo::{Affine, CubicBez, ParamCurve, Point, QuadBez, Rect, Vec2};
use serde_json::Value;
use std::f64::consts::TAU;
use std::path::Path;

/// Room left around the notes of an infinite canvas.
const MARGIN: f64 = 40.0;
/// Vector images (such as PDF pages) become pictures with this many pixels per unit.
const RASTER_SCALE: f64 = 2.0;

pub(crate) fn read(path: &Path) -> Result<Import, Error> {
    // Usually gzipped; some sync setups keep it unpacked for diffing.
    let json = crate::gunzip(std::fs::read(path)?)?;
    let root: Value = serde_json::from_slice(&json)
        .map_err(|_| Error::Invalid("This isn't an Rnote file.".into()))?;
    let snapshot = root.pointer("/data/engine_snapshot").ok_or_else(|| {
        let version = root["version"].as_str().unwrap_or("unknown");
        Error::Invalid(format!(
            "This Rnote file (version {version}) is too old to import. Open and save it in a current Rnote first."
        ))
    })?;
    convert(snapshot, crate::stem(path, "Imported"))
}

struct Converter {
    /// Ductus units per Rnote pixel.
    k: f64,
    pictures: Pictures,
    skipped: usize,
}

fn convert(snapshot: &Value, name: String) -> Result<Import, Error> {
    let config = &snapshot["document"]["config"];
    let format = &config["format"];
    let dpi = format["dpi"].as_f64().filter(|d| *d > 0.0).unwrap_or(96.0);
    let mut c = Converter {
        k: 96.0 / dpi,
        pictures: Pictures::default(),
        skipped: 0,
    };
    let background = background(&config["background"], c.k);

    let components = snapshot["stroke_components"].as_array();
    let mut items: Vec<(u64, Item)> = Vec::new();
    for (i, component) in components.into_iter().flatten().enumerate() {
        let Some(value) = component.get("value").filter(|v| !v.is_null()) else {
            continue;
        };
        let drawn = snapshot["chrono_components"][i].pointer("/value/t");
        let t = drawn.and_then(Value::as_u64).unwrap_or(i as u64);
        items.extend(c.items(value).into_iter().map(|item| (t, item)));
    }
    items.sort_by_key(|(t, _)| *t);
    let items = items.into_iter().map(|(_, item)| item);

    let mut warnings = Vec::new();
    if c.skipped > 0 {
        warnings.push(format!(
            "{} element(s) Ductus can't show yet were left out.",
            c.skipped
        ));
    }
    let layout = config.get("layout").or_else(|| config.get("expand_mode"));
    let page = match layout.and_then(Value::as_str) {
        Some("fixed_size" | "continuous_vertical" | "endless_vertical") => {
            let units = |v: &Value| v.as_f64().map(|v| v * c.k);
            let height = units(&format["height"]).unwrap_or(1587.0 * c.k);
            let sheet = || Sheet {
                width: units(&format["width"]).unwrap_or(1123.0 * c.k),
                height,
                background: Some(background),
                ..Sheet::default()
            };
            let used = units(&snapshot["document"]["height"]).unwrap_or(height);
            assemble(name, paged(items, sheet, used), &[], c.pictures)?
        }
        _ => {
            let settings = PageSettings {
                kind: PageKind::Endless,
                background,
            };
            ImportedPage {
                name,
                document: Document::with_items(settings, endless(items.collect())),
                pdf: None,
                pictures: c.pictures.0,
            }
        }
    };
    Ok(Import::page(page, warnings))
}

/// Each item goes onto the page it starts on.
fn paged(items: impl Iterator<Item = Item>, sheet: impl Fn() -> Sheet, used: f64) -> Vec<Sheet> {
    // Coordinates come from the file: far-off ones land on the last of at most MAX_PAGES pages.
    const MAX_PAGES: f64 = 2000.0;
    let height = sheet().height;
    let count = (used / height).round().clamp(1.0, MAX_PAGES) as usize;
    let mut sheets: Vec<Sheet> = std::iter::repeat_with(&sheet).take(count).collect();
    for item in items {
        let top = corner(&item).map_or(0.0, |p| p.y);
        let index = (top / height).floor().clamp(0.0, MAX_PAGES - 1.0) as usize;
        if index >= sheets.len() {
            sheets.resize_with(index + 1, &sheet);
        }
        sheets[index]
            .items
            .push(item.moved(0.0, -(index as f64) * height));
    }
    sheets
}

/// Moved so nothing lies left of or above the page's corner.
fn endless(items: Vec<Item>) -> impl Iterator<Item = Item> {
    let corners = items.iter().filter_map(corner);
    let least = corners.fold((MARGIN, MARGIN), |(x, y), p| (p.x.min(x), p.y.min(y)));
    let (dx, dy) = (MARGIN - least.0, MARGIN - least.1);
    items.into_iter().map(move |i| i.moved(dx, dy))
}

/// The top left corner, for ink of its points.
fn corner(item: &Item) -> Option<Point> {
    let rect = match item {
        Item::Stroke(s) => ductus_ink::points_bounds(&s.points)?,
        item => ductus_ink::item_rect(item.as_ref()),
    };
    Some(rect.origin())
}

fn background(bg: &Value, k: f64) -> PageBackground {
    let defaults = PageBackground::default();
    let pattern = match bg["pattern"].as_str() {
        Some("lines") => PatternStyle::Lined,
        Some("grid") => PatternStyle::Grid,
        Some("isometric_grid") => PatternStyle::Isometric,
        Some("dots" | "isometric_dots") => PatternStyle::Dotted,
        Some(_) => PatternStyle::Blank,
        None => defaults.pattern,
    };
    let opaque = |v: &Value| color(v).map(|c| Rgba { a: 1.0, ..c });
    PageBackground {
        pattern,
        spacing: point(&bg["pattern_size"]).map_or(pattern.default_spacing(), |p| p.y * k),
        paper: opaque(&bg["color"]).unwrap_or(defaults.paper),
        ink: opaque(&bg["pattern_color"]).unwrap_or(defaults.ink),
    }
}

impl Converter {
    fn items(&mut self, value: &Value) -> Vec<Item> {
        let items: Vec<Item> = match tagged(value) {
            Some(("brushstroke", v)) => self.brush(v).map(Item::Stroke).into_iter().collect(),
            Some(("shapestroke", v)) => self.shape(v).into_iter().map(Item::Stroke).collect(),
            Some(("textstroke", v)) => self.text(v).map(Item::Text).into_iter().collect(),
            Some(("bitmapimage", v)) => self.bitmap(v).map(Item::Image).into_iter().collect(),
            Some(("vectorimage", v)) => self.vector(v).map(Item::Image).into_iter().collect(),
            _ => Vec::new(),
        };
        self.skipped += usize::from(items.is_empty());
        items
    }

    fn brush(&self, v: &Value) -> Option<Stroke> {
        let path = &v["path"];
        let mut points = vec![element(&path["start"])?];
        for segment in path["segments"].as_array()? {
            let (kind, segment) = tagged(segment)?;
            let &(from, pressure) = points.last()?;
            let (to, end_pressure) = element(&segment["end"])?;
            let mut curve = |c: &dyn Fn(f64) -> Point| {
                points.extend((1..=8).map(|i| {
                    let t = f64::from(i) / 8.0;
                    (c(t), pressure + (end_pressure - pressure) * t)
                }));
            };
            match kind {
                "lineto" => points.push((to, end_pressure)),
                "quadbezto" => {
                    let bez = QuadBez::new(from, point(&segment["cp"])?, to);
                    curve(&|t| bez.eval(t));
                }
                "cubbezto" => {
                    let (c1, c2) = (point(&segment["cp1"])?, point(&segment["cp2"])?);
                    let bez = CubicBez::new(from, c1, c2, to);
                    curve(&|t| bez.eval(t));
                }
                _ => {}
            }
        }
        let (kind, options) = tagged(&v["style"])?;
        let mut style = self.line_style(kind, options)?;
        if style.tool == Tool::Highlighter {
            return Some(self.stroke(style, points.into_iter().map(|(p, _)| (p, 1.0))));
        }
        style.pattern = match options["line_style"].as_str() {
            Some("dotted") => LinePattern::Dotted,
            Some(s) if s.starts_with("dashed") => LinePattern::Dashed,
            _ => LinePattern::Solid,
        };
        let curve = match kind {
            "rough" => "const",
            "textured" => "linear",
            _ => options["pressure_curve"].as_str().unwrap_or("linear"),
        };
        let ratio = |p: f64| match curve {
            "const" => 1.0,
            "sqrt" => p.sqrt(),
            "cbrt" => p.cbrt(),
            "pow2" => p.powi(2),
            "pow3" => p.powi(3),
            _ => p,
        };
        let points = points.into_iter();
        let points = points.map(|(at, p)| (at, pressure_for(ratio(p.clamp(0.0, 1.0)))));
        Some(self.stroke(style, points))
    }

    /// Without a stroke color (only filled) there is nothing to draw as ink.
    fn line_style(&self, kind: &str, options: &Value) -> Option<StrokeStyle> {
        let color = color(&options["stroke_color"])?;
        // See-through ink is how Rnote highlights.
        let highlighter = color.a < 0.95 && kind != "textured";
        Some(StrokeStyle {
            tool: if highlighter {
                Tool::Highlighter
            } else {
                Tool::Pen
            },
            color: Rgba {
                a: if highlighter { 1.0 } else { color.a },
                ..color
            },
            width: options["stroke_width"].as_f64().unwrap_or(2.0) * self.k,
            pattern: LinePattern::Solid,
        })
    }

    fn stroke(&self, style: StrokeStyle, points: impl Iterator<Item = (Point, f64)>) -> Stroke {
        stroke(
            style,
            points.map(|(at, p)| (at.x * self.k, at.y * self.k, p)),
        )
    }

    fn shape(&self, v: &Value) -> Vec<Stroke> {
        let style = tagged(&v["style"]).and_then(|(kind, options)| self.line_style(kind, options));
        let (Some(style), Some(lines)) = (style, outlines(&v["shape"])) else {
            return Vec::new();
        };
        lines
            .into_iter()
            .map(|line| self.stroke(style, line.into_iter().map(|at| (at, 1.0))))
            .collect()
    }

    fn text(&self, v: &Value) -> Option<TextBox> {
        let text = v["text"].as_str().filter(|t| !t.trim().is_empty())?;
        let place = affine(v).unwrap_or_default();
        let (at, angle) = (place.translation(), crate::degrees(place));
        let style = &v["text_style"];
        let size = style["font_size"].as_f64().unwrap_or(32.0);
        let (width, height) = text_size(text, size);
        let width = (style["max_width"].as_f64().unwrap_or(width) + 8.0) * self.k;
        let height = height * self.k + 8.0;
        // Rnote turns text about its first corner.
        let shift = ductus_ink::growth_shift(angle, width, height);
        Some(TextBox {
            id: StrokeId(0),
            markdown: plain_markdown(text),
            x: at.x * self.k + shift.x,
            y: at.y * self.k + shift.y,
            width,
            height,
            angle,
            scale: size * self.k / TextBox::FONT_SIZE,
        })
    }

    fn bitmap(&mut self, v: &Value) -> Option<Image> {
        let image = &v["image"];
        let size = |key: &str| u32::try_from(image[key].as_u64()?).ok();
        let mut data = base64::engine::general_purpose::STANDARD
            .decode(image["data"].as_str()?)
            .ok()?;
        // Rnote keeps premultiplied RGBA.
        for px in data.as_chunks_mut::<4>().0 {
            let a = u32::from(px[3]);
            if a > 0 && a < 255 {
                for c in &mut px[..3] {
                    *c = ((u32::from(*c) * 255 + a / 2) / a).min(255) as u8;
                }
            }
        }
        let rgba = image::RgbaImage::from_raw(size("pixel_width")?, size("pixel_height")?, data)?;
        let (rect, angle) = rectangle(&v["rectangle"])?;
        self.place(&encode_png(&rgba.into())?, rect, angle)
    }

    fn vector(&mut self, v: &Value) -> Option<Image> {
        use resvg::{tiny_skia, usvg};
        let (rect, angle) = rectangle(&v["rectangle"])?;
        // Only pictures inside the file: a link could name any file on this computer.
        let mut resolvers = usvg::Resolvers::default();
        resolvers.image_href.resolve_string = Box::new(|_, _, _| None);
        let options = usvg::Options::default();
        let tree = usvg::Tree::from_str(v["svg_data"].as_str()?, &options, &resolvers).ok()?;
        let pixels = |extent: f64| (extent * self.k * RASTER_SCALE).clamp(1.0, 4096.0);
        let (w, h) = (pixels(rect.width()), pixels(rect.height()));
        let mut pixmap = tiny_skia::Pixmap::new(w as u32, h as u32)?;
        let (sx, sy) = (
            w as f32 / tree.size().width(),
            h as f32 / tree.size().height(),
        );
        let scale = tiny_skia::Transform::from_scale(sx, sy);
        resvg::render(&tree, scale, &mut pixmap.as_mut());
        self.place(&pixmap.encode_png().ok()?, rect, angle)
    }

    fn place(&mut self, png: &[u8], rect: Rect, angle: f64) -> Option<Image> {
        Some(Image {
            id: StrokeId(0),
            source: self.pictures.add(png)?,
            x: rect.x0 * self.k,
            y: rect.y0 * self.k,
            width: rect.width() * self.k,
            height: rect.height() * self.k,
            angle,
        })
    }
}

fn point(v: &Value) -> Option<Point> {
    Some(Point::new(v[0].as_f64()?, v[1].as_f64()?))
}

/// A path element's position and pressure.
fn element(v: &Value) -> Option<(Point, f64)> {
    Some((point(&v["pos"])?, v["pressure"].as_f64().unwrap_or(0.5)))
}

fn color(v: &Value) -> Option<Rgba> {
    let channel = |k: &str| v[k].as_f64().map(|c| c.clamp(0.0, 1.0) as f32);
    Some(Rgba {
        r: channel("r")?,
        g: channel("g")?,
        b: channel("b")?,
        a: channel("a").unwrap_or(1.0),
    })
}

/// `{"smooth": {...}}` as ("smooth", {...}).
fn tagged(v: &Value) -> Option<(&str, &Value)> {
    let (kind, value) = v.as_object()?.iter().next()?;
    Some((kind, value))
}

/// Rnote 0.15 stores glam's six numbers; 0.13 a 3x3 nalgebra matrix by columns.
fn affine(v: &Value) -> Option<Affine> {
    let numbers =
        |v: &Value| -> Option<Vec<f64>> { v.as_array()?.iter().map(Value::as_f64).collect() };
    let glam = v.get("affine").and_then(numbers);
    if let Some(&[a, b, c, d, e, f]) = glam.as_deref() {
        return Some(Affine::new([a, b, c, d, e, f]));
    }
    match numbers(v.pointer("/transform/affine")?)?[..] {
        [a, b, _, c, d, _, e, f, _] => Some(Affine::new([a, b, c, d, e, f])),
        _ => None,
    }
}

/// A rectangle before it's turned and moved.
fn cuboid(v: &Value) -> Option<Rect> {
    let half = point(&v["cuboid"]["half_extents"])?;
    Some(Rect::new(-half.x, -half.y, half.x, half.y))
}

/// A rectangle before its turn, and the turn in degrees.
fn rectangle(v: &Value) -> Option<(Rect, f64)> {
    Some(crate::placed(affine(v)?, cuboid(v)?))
}

/// A shape as the lines that draw it.
fn outlines(shape: &Value) -> Option<Vec<Vec<Point>>> {
    let (kind, v) = tagged(shape)?;
    let at = |key: &str| point(&v[key]);
    let sampled = |steps: u32, f: &dyn Fn(f64) -> Point| -> Vec<Point> {
        let steps = 0..=steps;
        let last = f64::from(*steps.end());
        steps.map(|i| f(f64::from(i) / last)).collect()
    };
    let line = match kind {
        "line" => vec![at("start")?, at("end")?],
        "arrow" => {
            let (start, tip) = (at("start")?, at("tip")?);
            let back = start - tip;
            let length = back.hypot().max(f64::EPSILON);
            let head = back / length * (length * 0.3).min(24.0);
            let side = |degrees: f64| {
                let (sin, cos) = degrees.to_radians().sin_cos();
                tip + Vec2::new(head.x * cos - head.y * sin, head.x * sin + head.y * cos)
            };
            return Some(vec![vec![start, tip], vec![side(30.0), tip, side(-30.0)]]);
        }
        "rect" => {
            let (r, turn) = (cuboid(v)?, affine(v)?);
            [
                (r.x0, r.y0),
                (r.x1, r.y0),
                (r.x1, r.y1),
                (r.x0, r.y1),
                (r.x0, r.y0),
            ]
            .map(|p| turn * Point::from(p))
            .to_vec()
        }
        "ellipse" => {
            let (radii, turn) = (at("radii")?, affine(v)?);
            sampled(64, &|t| {
                let (sin, cos) = (TAU * t).sin_cos();
                turn * Point::new(radii.x * cos, radii.y * sin)
            })
        }
        "quadbez" => {
            let bez = QuadBez::new(at("start")?, at("cp")?, at("end")?);
            sampled(24, &|t| bez.eval(t))
        }
        "cubbez" => {
            let bez = CubicBez::new(at("start")?, at("cp1")?, at("cp2")?, at("end")?);
            sampled(32, &|t| bez.eval(t))
        }
        "polyline" | "polygon" => {
            let start = at("start")?;
            let path = v["path"].as_array()?.iter().filter_map(point);
            let closing = (kind == "polygon").then_some(start);
            [start].into_iter().chain(path).chain(closing).collect()
        }
        _ => return None,
    };
    Some(vec![line])
}

#[cfg(test)]
mod tests;
