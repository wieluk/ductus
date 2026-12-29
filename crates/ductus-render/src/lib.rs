mod dark;

pub use dark::{dark_color, darken, darken_area, kept_color};

use ductus_core::{
    Document, InkPoint, PageKind, PageSettings, PatternStyle, Rgba, Stroke, StrokeStyle, Tool,
};
use kurbo::{Affine, PathEl, Point, Rect};
use tiny_skia::{
    Color, FillRule, FilterQuality, Mask, Paint, Path, PathBuilder, Pattern, Pixmap, PixmapPaint,
    Shader, SpreadMode, Transform,
};

/// Highlights go beneath ink so they never dull it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layer {
    Highlight,
    Ink,
}

#[derive(Debug, Clone)]
pub struct StrokePath {
    pub bounds: Rect,
    pub layer: Layer,
    path: Path,
    color: Rgba,
}

impl StrokePath {
    pub fn new(stroke: &Stroke) -> Option<Self> {
        Self::from_points(&stroke.points, &stroke.style)
    }

    pub fn from_points(points: &[InkPoint], style: &StrokeStyle) -> Option<Self> {
        let outline = ductus_ink::outline(points, style);
        let path = to_skia_path(&outline)?;
        Some(Self {
            bounds: kurbo::Shape::bounding_box(&outline),
            layer: match style.tool {
                Tool::Pen => Layer::Ink,
                Tool::Highlighter => Layer::Highlight,
            },
            path,
            color: style.color,
        })
    }

    /// For a page that is darkened afterwards: highlights keep their colour, or they would hardly show.
    pub fn for_dark_page(mut self) -> Self {
        if self.layer == Layer::Highlight {
            self.color = kept_color(self.color);
        }
        self
    }

    pub fn fill(path: &kurbo::BezPath, color: Rgba) -> Option<Self> {
        Some(Self {
            bounds: kurbo::Shape::bounding_box(path),
            layer: Layer::Ink,
            path: to_skia_path(path)?,
            color,
        })
    }
}

fn to_skia_path(path: &kurbo::BezPath) -> Option<Path> {
    let mut b = PathBuilder::new();
    let f = |v: f64| v as f32;
    for el in path.elements() {
        match *el {
            PathEl::MoveTo(p) => b.move_to(f(p.x), f(p.y)),
            PathEl::LineTo(p) => b.line_to(f(p.x), f(p.y)),
            PathEl::QuadTo(c, p) => b.quad_to(f(c.x), f(c.y), f(p.x), f(p.y)),
            PathEl::CurveTo(c1, c2, p) => {
                b.cubic_to(f(c1.x), f(c1.y), f(c2.x), f(c2.y), f(p.x), f(p.y))
            }
            PathEl::ClosePath => b.close(),
        }
    }
    b.finish()
}

pub fn skia_color(c: Rgba) -> Color {
    Color::from_rgba(c.r, c.g, c.b, c.a).unwrap_or(Color::BLACK)
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Viewport {
    pub origin: Point,
    /// Device pixels per document unit (zoom × device pixel ratio).
    pub scale: f64,
}

impl Viewport {
    pub fn doc_rect(&self, width: u32, height: u32) -> Rect {
        Rect::new(
            self.origin.x,
            self.origin.y,
            self.origin.x + f64::from(width) / self.scale,
            self.origin.y + f64::from(height) / self.scale,
        )
    }

    pub fn to_px(&self, p: Point) -> Point {
        ((p - self.origin) * self.scale).to_point()
    }

    pub fn to_px_rect(&self, r: Rect) -> Rect {
        Rect::from_points(self.to_px(r.origin()), self.to_px(Point::new(r.x1, r.y1)))
    }

    /// Rules get a little thicker as the page is zoomed in.
    fn line_width(&self) -> f64 {
        self.scale.sqrt().clamp(1.0, 2.0).round()
    }

    fn transform(&self) -> Transform {
        let s = self.scale as f32;
        Transform::from_row(
            s,
            0.0,
            0.0,
            s,
            (-self.origin.x * self.scale) as f32,
            (-self.origin.y * self.scale) as f32,
        )
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct PageLayout {
    pub settings: PageSettings,
    pub sheets: Vec<Rect>,
}

impl PageLayout {
    pub fn for_document(doc: &Document, spare: usize) -> Self {
        Self {
            settings: *doc.settings(),
            sheets: doc
                .sheets(spare)
                .into_iter()
                .map(|(x, y, w, h)| Rect::new(x, y, x + w, y + h))
                .collect(),
        }
    }

    pub fn sheet_rects(&self) -> &[Rect] {
        &self.sheets
    }

    pub fn is_paper(&self) -> bool {
        !matches!(self.settings.kind, PageKind::Endless)
    }
}

/// A character of a PDF page and where it is on its sheet, in document units. Line breaks and
/// some spaces are nowhere: their rectangles are empty.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PageChar {
    pub c: char,
    pub rect: Rect,
}

/// Where a link of a PDF leads.
#[derive(Debug, Clone, PartialEq)]
pub enum LinkTarget {
    Web(String),
    /// `at` as the PDF counts, in points from its corner.
    Sheet {
        sheet: usize,
        at: Option<(f64, f64)>,
    },
}

/// A link of a PDF page and where it is on its sheet, in document units.
#[derive(Debug, Clone, PartialEq)]
pub struct PageLink {
    pub rect: Rect,
    pub target: LinkTarget,
}

pub trait SheetPainter {
    fn paint(&self, index: usize, sheet: Rect, pixmap: &mut Pixmap, vp: &Viewport);

    /// The text of a sheet in reading order.
    fn chars(&self, _index: usize) -> Vec<PageChar> {
        Vec::new()
    }

    fn links(&self, _index: usize) -> Vec<PageLink> {
        Vec::new()
    }

    /// Where a link's place is on its sheet, in document units.
    fn place(&self, _index: usize, _at: (f64, f64)) -> Option<Point> {
        None
    }

    /// Its table of contents: depth, title and sheet.
    fn contents(&self) -> Vec<(u8, String, usize)> {
        Vec::new()
    }
}

fn solid(color: Rgba) -> Paint<'static> {
    Paint {
        shader: Shader::SolidColor(skia_color(color)),
        anti_alias: false,
        ..Paint::default()
    }
}

fn smooth(color: Rgba) -> Paint<'static> {
    Paint {
        anti_alias: true,
        ..solid(color)
    }
}

fn fill_px(pixmap: &mut Pixmap, px: Rect, paint: &Paint) {
    let [x0, y0, x1, y1] = [px.x0, px.y0, px.x1, px.y1].map(|v| v.round() as f32);
    if let Some(r) = tiny_skia::Rect::from_ltrb(x0, y0, x1, y1) {
        pixmap.fill_rect(r, paint, Transform::identity(), None);
    }
}

/// The pattern of one sheet, or of the part of an endless page in view.
fn render_ruling(pixmap: &mut Pixmap, vp: &Viewport, settings: &PageSettings, sheet: Rect) {
    let ruling = settings.ruling((sheet.x0, sheet.y0, sheet.x1, sheet.y1));
    let (x0, y0, x1, y1) = ruling.area;
    render_pattern(
        pixmap,
        vp,
        settings,
        Rect::new(x0, y0, x1, y1),
        ruling.origin.into(),
    );
    let line = vp.line_width();
    let paint = solid(ductus_core::MARGIN_LINE);
    for (x0, y0, x1, y1) in ruling.marks {
        let mut mark = vp.to_px_rect(Rect::new(x0, y0, x1, y1));
        if x0 == x1 {
            mark.x1 += line;
        } else {
            mark.y1 = mark.y0 + line;
        }
        fill_px(pixmap, mark, &paint);
    }
}

fn render_pattern(
    pixmap: &mut Pixmap,
    vp: &Viewport,
    settings: &PageSettings,
    area: Rect,
    origin: Point,
) {
    let bg = &settings.background;
    let step = bg.spacing * vp.scale;
    let densest = if bg.pattern == PatternStyle::Music {
        3.0
    } else {
        6.0
    };
    if bg.pattern == PatternStyle::Blank || bg.spacing <= 0.0 || step < densest {
        return; // too dense to be useful at this zoom
    }
    let visible = area.intersect(vp.doc_rect(pixmap.width(), pixmap.height()));
    if visible.is_zero_area() {
        return;
    }
    let paint = solid(bg.ink);
    let shown = vp.to_px_rect(visible);
    let px = |k: i64| {
        vp.to_px(Point::new(origin.x + k as f64 * bg.spacing, 0.0))
            .x
    };
    let py = |k: i64| {
        vp.to_px(Point::new(0.0, origin.y + k as f64 * bg.spacing))
            .y
    };
    let first = |lo: f64, o: f64| ((lo - o) / bg.spacing).floor() as i64 + 1;
    let last = |hi: f64, o: f64| ((hi - o) / bg.spacing).ceil() as i64 - 1;
    let line = vp.line_width();

    let rows = first(visible.y0, origin.y)..=last(visible.y1, origin.y);
    let cols = first(visible.x0, origin.x)..=last(visible.x1, origin.x);
    match bg.pattern {
        PatternStyle::Blank => {}
        PatternStyle::Isometric => {
            let mut b = PathBuilder::new();
            let lines = ductus_core::isometric_lines(
                bg.spacing,
                (origin.x, origin.y),
                (visible.x0, visible.y0, visible.x1, visible.y1),
            );
            for (x0, y0, x1, y1) in lines {
                let [from, to] = [(x0, y0), (x1, y1)].map(|p| vp.to_px(p.into()));
                b.move_to(from.x as f32, from.y as f32);
                b.line_to(to.x as f32, to.y as f32);
            }
            if let Some(path) = b.finish() {
                let stroke = tiny_skia::Stroke {
                    width: line as f32,
                    ..tiny_skia::Stroke::default()
                };
                pixmap.stroke_path(&path, &smooth(bg.ink), &stroke, Transform::identity(), None);
            }
        }
        PatternStyle::Lined | PatternStyle::Cornell | PatternStyle::Music | PatternStyle::Grid => {
            for k in rows.clone().filter(|&k| bg.pattern.has_row(k)) {
                let y = py(k);
                fill_px(pixmap, Rect::new(shown.x0, y, shown.x1, y + line), &paint);
            }
            if bg.pattern == PatternStyle::Grid {
                for k in cols {
                    let x = px(k);
                    fill_px(pixmap, Rect::new(x, shown.y0, x + line, shown.y1), &paint);
                }
            }
        }
        PatternStyle::Dotted => {
            let dot = (1.5 * vp.scale.sqrt()).clamp(2.0, 4.0).round();
            for j in rows {
                for k in cols.clone() {
                    let dot = Rect::from_center_size((px(k), py(j)), (dot, dot));
                    fill_px(pixmap, dot, &paint);
                }
            }
        }
    }
}

pub fn render_page_background(
    pixmap: &mut Pixmap,
    vp: &Viewport,
    layout: &PageLayout,
    desk: Rgba,
    painter: Option<&dyn SheetPainter>,
) {
    let settings = &layout.settings;
    let view = vp.doc_rect(pixmap.width(), pixmap.height());
    if !layout.is_paper() {
        pixmap.fill(skia_color(settings.background.paper));
        render_ruling(pixmap, vp, settings, view.inflate(1.0, 1.0));
        return;
    }
    pixmap.fill(skia_color(desk));
    let edge = solid(Rgba::rgb(
        (desk.r * 0.85).min(1.0),
        (desk.g * 0.85).min(1.0),
        (desk.b * 0.86).min(1.0),
    ));
    let paper = solid(settings.background.paper);
    for (index, sheet) in layout.sheet_rects().iter().copied().enumerate() {
        if !sheet.overlaps(view) {
            continue;
        }
        let px = vp.to_px_rect(sheet);
        // A one pixel edge around each sheet separates it from the desk.
        fill_px(pixmap, px.inflate(1.0, 1.0), &edge);
        fill_px(pixmap, px, &paper);
        match painter {
            Some(painter) => painter.paint(index, sheet, pixmap, vp),
            None => render_ruling(pixmap, vp, settings, sheet),
        }
    }
}

pub fn ink_clip(pixmap: &Pixmap, vp: &Viewport, layout: &PageLayout) -> Option<Mask> {
    if !layout.is_paper() {
        return None;
    }
    let mut mask = Mask::new(pixmap.width(), pixmap.height())?;
    let view = vp.doc_rect(pixmap.width(), pixmap.height());
    for sheet in layout.sheet_rects().iter().filter(|s| s.overlaps(view)) {
        let r = tiny_skia::Rect::from_ltrb(
            sheet.x0 as f32,
            sheet.y0 as f32,
            sheet.x1 as f32,
            sheet.y1 as f32,
        )?;
        mask.fill_path(
            &PathBuilder::from_rect(r),
            FillRule::Winding,
            false,
            vp.transform(),
        );
    }
    Some(mask)
}

pub fn render_strokes<'a>(
    pixmap: &mut Pixmap,
    vp: &Viewport,
    strokes: impl IntoIterator<Item = &'a StrokePath>,
    clip: Option<&Mask>,
) {
    render_strokes_moved(pixmap, vp, strokes, kurbo::Affine::IDENTITY, clip);
}

/// Highlights beneath the ink, moved by `t`.
pub fn render_layered(
    pixmap: &mut Pixmap,
    vp: &Viewport,
    strokes: &[&StrokePath],
    t: kurbo::Affine,
    clip: Option<&Mask>,
) {
    for layer in [Layer::Highlight, Layer::Ink] {
        let strokes = strokes.iter().copied().filter(|p| p.layer == layer);
        render_strokes_moved(pixmap, vp, strokes, t, clip);
    }
}

/// Draws outlines moved by `t` (a selection being dragged) without building new ones.
fn render_strokes_moved<'a>(
    pixmap: &mut Pixmap,
    vp: &Viewport,
    strokes: impl IntoIterator<Item = &'a StrokePath>,
    t: kurbo::Affine,
    clip: Option<&Mask>,
) {
    let area = vp.doc_rect(pixmap.width(), pixmap.height());
    let [a, b, c, d, e, f] = t.as_coeffs().map(|v| v as f32);
    let transform = vp
        .transform()
        .pre_concat(Transform::from_row(a, b, c, d, e, f));
    let mut paint = smooth(Rgba::BLACK);
    for stroke in strokes {
        if !t.transform_rect_bbox(stroke.bounds).overlaps(area) {
            continue;
        }
        paint.shader = Shader::SolidColor(skia_color(stroke.color));
        pixmap.fill_path(&stroke.path, &paint, FillRule::Winding, transform, clip);
    }
}

pub fn render_guide(
    pixmap: &mut Pixmap,
    vp: &Viewport,
    points: &[Point],
    closed: bool,
    color: Rgba,
) {
    if points.len() < 2 {
        return;
    }
    let mut b = PathBuilder::new();
    for (i, p) in points.iter().enumerate() {
        let p = vp.to_px(*p);
        if i == 0 {
            b.move_to(p.x as f32, p.y as f32);
        } else {
            b.line_to(p.x as f32, p.y as f32);
        }
    }
    if closed {
        b.close();
    }
    let Some(path) = b.finish() else { return };
    let stroke = tiny_skia::Stroke {
        width: 2.0,
        dash: tiny_skia::StrokeDash::new(vec![6.0, 4.0], 0.0),
        ..tiny_skia::Stroke::default()
    };
    pixmap.stroke_path(&path, &smooth(color), &stroke, Transform::identity(), None);
}

/// How far a laser line glows to both sides together, in screen pixels.
pub const LASER_WIDTH: f64 = 16.0;

/// Smooth glowing lines; `width` is how many pixels of the target a screen pixel takes.
pub fn render_laser(
    pixmap: &mut Pixmap,
    vp: &Viewport,
    lines: &[Vec<Point>],
    width: f64,
    strength: f32,
) {
    let mut b = PathBuilder::new();
    for line in lines {
        let mut points = line.iter().map(|p| vp.to_px(*p)).peekable();
        let Some(first) = points.next() else { continue };
        b.move_to(first.x as f32, first.y as f32);
        let mut last = first;
        while let Some(p) = points.next() {
            last = p;
            if let Some(next) = points.peek() {
                let mid = p.midpoint(*next);
                b.quad_to(p.x as f32, p.y as f32, mid.x as f32, mid.y as f32);
            }
        }
        // A tap is a dot.
        b.line_to(last.x as f32 + 0.01, last.y as f32);
    }
    let Some(path) = b.finish() else { return };
    let red = |a: f32| Rgba {
        a: a * strength,
        ..Rgba::rgb(1.0, 0.12, 0.12)
    };
    let white = Rgba {
        a: 0.85 * strength,
        ..Rgba::rgb(1.0, 1.0, 1.0)
    };
    let layers = [
        (LASER_WIDTH, red(0.12)),
        (10.0, red(0.2)),
        (5.0, red(1.0)),
        (1.5, white),
    ];
    for (thickness, color) in layers {
        let stroke = tiny_skia::Stroke {
            width: (thickness * width) as f32,
            line_cap: tiny_skia::LineCap::Round,
            line_join: tiny_skia::LineJoin::Round,
            ..tiny_skia::Stroke::default()
        };
        pixmap.stroke_path(&path, &smooth(color), &stroke, Transform::identity(), None);
    }
}

/// Smaller copies are averaged so pictures drawn small don't shimmer.
pub struct Picture {
    levels: Vec<Pixmap>,
}

impl Picture {
    pub fn decode_png(bytes: &[u8]) -> Option<Self> {
        Pixmap::decode_png(bytes).ok().map(Self::from_pixmap)
    }

    fn from_pixmap(full: Pixmap) -> Self {
        let mut levels = vec![full];
        loop {
            let last = levels.last().expect("starts with one level");
            let (w, h) = (last.width() / 2, last.height() / 2);
            if w < 64 || h < 64 {
                break;
            }
            let Some(mut half) = Pixmap::new(w, h) else {
                break;
            };
            half.draw_pixmap(
                0,
                0,
                last.as_ref(),
                &PixmapPaint {
                    quality: FilterQuality::Bilinear,
                    ..PixmapPaint::default()
                },
                Transform::from_scale(0.5, 0.5),
                None,
            );
            levels.push(half);
        }
        Self { levels }
    }

    /// Drawn on a page that is darkened afterwards, it looks as it is.
    pub fn for_dark_page(&self) -> Self {
        let mut full = self.levels[0].clone();
        dark::undarken(&mut full);
        Self::from_pixmap(full)
    }

    pub fn size(&self) -> (u32, u32) {
        (self.levels[0].width(), self.levels[0].height())
    }
}

/// The picture in `rect`, which is then turned.
pub fn render_picture(
    pixmap: &mut Pixmap,
    vp: &Viewport,
    picture: &Picture,
    rect: Rect,
    turn: Affine,
    clip: Option<&Mask>,
) {
    let area = vp.doc_rect(pixmap.width(), pixmap.height());
    if !turn.transform_rect_bbox(rect).overlaps(area) || rect.width() <= 0.0 || rect.height() <= 0.0
    {
        return;
    }
    // The smallest copy that still has at least one pixel per device pixel.
    let target = rect.width() * vp.scale;
    let level = picture
        .levels
        .iter()
        .rev()
        .find(|l| f64::from(l.width()) >= target)
        .unwrap_or(&picture.levels[0]);
    let (width, height) = (level.width() as f32, level.height() as f32);
    let Some(whole) = tiny_skia::Rect::from_xywh(0.0, 0.0, width, height) else {
        return;
    };
    let [a, b, c, d, x, y] = turn.as_coeffs().map(|v| v as f32);
    let transform = vp
        .transform()
        .pre_concat(Transform::from_row(a, b, c, d, x, y))
        .pre_translate(rect.x0 as f32, rect.y0 as f32)
        .pre_scale(
            (rect.width() / f64::from(level.width())) as f32,
            (rect.height() / f64::from(level.height())) as f32,
        );
    let paint = Paint {
        shader: Pattern::new(
            level.as_ref(),
            SpreadMode::Pad,
            FilterQuality::Bicubic,
            1.0,
            Transform::identity(),
        ),
        // Slanted edges would be jagged.
        anti_alias: turn != Affine::IDENTITY,
        ..Paint::default()
    };
    pixmap.fill_rect(whole, &paint, transform, clip);
}

pub fn render_handle(pixmap: &mut Pixmap, vp: &Viewport, at: Point, color: Rgba) {
    let at = vp.to_px(at);
    let mut paint = smooth(color);
    for (radius, fill) in [(7.0, skia_color(color)), (5.0, Color::WHITE)] {
        let Some(circle) = PathBuilder::from_circle(at.x as f32, at.y as f32, radius) else {
            return;
        };
        paint.shader = Shader::SolidColor(fill);
        pixmap.fill_path(
            &circle,
            &paint,
            FillRule::Winding,
            Transform::identity(),
            None,
        );
    }
}

#[cfg(test)]
mod tests;
