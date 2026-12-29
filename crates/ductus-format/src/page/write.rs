//! Writing pages.

use super::markdown::markdown_html;
use super::numbers::{n2, n3};
use super::path::push_path_data;
use super::{BASE64, DX_NS, FORMAT_VERSION, PNG_DATA, PageFile, SVG_NS};
use base64::Engine as _;
use ductus_core::{
    Document, Image, InkPoint, ItemRef, LinePattern, MathBox, Moment, Orientation, PageBackground,
    PageKind, PatternStyle, STAFF_PERIOD, Stroke, TextBox, Tool, UNITS_PER_MM, fingerprints,
};
use ductus_ink::item_box;
use kurbo::Rect;
use std::fmt::{self, Write as _};

pub fn write_page(page: &PageFile) -> String {
    // About 90 bytes per point: its sample and two outline segments.
    let strokes = page.document.strokes();
    let points: usize = strokes.iter().map(|s| s.points.len()).sum();
    let mut svg = String::with_capacity(4096 + strokes.len() * 256 + points * 90);
    push_page(&mut svg, page).expect("a string takes any text");
    svg
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('"', "&quot;")
        .replace('<', "&lt;")
        .replace('\n', "&#10;")
}

/// `x="…" y="…" width="…" height="…"`
struct Place(Rect);

impl fmt::Display for Place {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let (x, y, w, h) = (self.0.x0, self.0.y0, self.0.width(), self.0.height());
        let (x, y, w, h) = (n2(x), n2(y), n2(w), n2(h));
        write!(f, r#"x="{x}" y="{y}" width="{w}" height="{h}""#)
    }
}

/// ` dx:angle="…"`, or nothing.
struct Angle(f64);

impl fmt::Display for Angle {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self.0 {
            0.0 => Ok(()),
            angle => write!(f, r#" dx:angle="{}""#, n3(angle)),
        }
    }
}

/// Where a box is and how it is turned, for other viewers as well.
struct Turned(Rect, f64);

impl fmt::Display for Turned {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let Self(rect, angle) = *self;
        Place(rect).fmt(f)?;
        if angle != 0.0 {
            let (a, x, y) = (n3(angle), n2(rect.center().x), n2(rect.center().y));
            write!(f, r#" transform="rotate({a} {x} {y})""#)?;
        }
        Angle(angle).fmt(f)
    }
}

/// ` dx:at="…"`, or nothing.
struct At(Option<Moment>);

impl fmt::Display for At {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self.0 {
            Some(moment) => write!(f, r#" dx:at="{moment}""#),
            None => Ok(()),
        }
    }
}

/// The page's sheets, if it has any, and all of its area.
fn areas(doc: &Document) -> (Vec<Rect>, Rect) {
    let sheets: Vec<Rect> = doc
        .sheets(0)
        .into_iter()
        .map(|(x, y, w, h)| Rect::new(x, y, x + w, y + h))
        .collect();
    let all = sheets.iter().copied().reduce(|a, b| a.union(b));
    let all = all.unwrap_or_else(|| {
        let items = doc.unordered().map(ductus_ink::item_rect);
        items
            .reduce(|a, b| a.union(b))
            .map_or(Rect::new(0.0, 0.0, 800.0, 600.0), |r| r.inflate(24.0, 24.0))
    });
    (sheets, all)
}

/// One tile of the pattern, its first line a unit below the tile's top so none is cut.
fn pattern_def(bg: &PageBackground) -> Option<String> {
    let s = n3(bg.spacing).to_string();
    let ink = bg.ink.to_hex();
    let (mut width, mut height) = (s.clone(), s.clone());
    let content = match bg.pattern {
        PatternStyle::Blank => return None,
        PatternStyle::Lined | PatternStyle::Cornell => {
            format!(r#"<path d="M0,1H{s}" stroke="{ink}" stroke-width="0.6"/>"#)
        }
        PatternStyle::Music => {
            height = n3(bg.spacing * STAFF_PERIOD as f64).to_string();
            let lines: String = (0..STAFF_PERIOD)
                .filter(|&k| bg.pattern.has_row(k))
                .map(|k| format!("M0,{}H{s}", n3(1.0 + k as f64 * bg.spacing)))
                .collect();
            format!(r#"<path d="{lines}" stroke="{ink}" stroke-width="0.6"/>"#)
        }
        PatternStyle::Isometric => {
            let w = bg.spacing * 3f64.sqrt();
            width = n3(w).to_string();
            let half = n3(w / 2.0);
            format!(
                r#"<path d="M0,0V{s}M{half},0V{s}M{width},0V{s}M0,0L{width},{s}M0,{s}L{width},0" fill="none" stroke="{ink}" stroke-width="0.5"/>"#
            )
        }
        PatternStyle::Grid => {
            format!(r#"<path d="M0,{s}H{s}M{s},0V{s}" stroke="{ink}" stroke-width="0.5"/>"#)
        }
        PatternStyle::Dotted => format!(
            r#"<circle cx="0" cy="0" r="0.8" fill="{ink}"/><circle cx="{s}" cy="0" r="0.8" fill="{ink}"/><circle cx="0" cy="{s}" r="0.8" fill="{ink}"/><circle cx="{s}" cy="{s}" r="0.8" fill="{ink}"/>"#
        ),
    };
    Some(format!(
        r#"<pattern id="dx-pattern" patternUnits="userSpaceOnUse" width="{width}" height="{height}">{content}</pattern>"#
    ))
}

/// The numbers of each point, points apart by spaces.
fn push_points(
    svg: &mut String,
    points: &[InkPoint],
    push: impl Fn(&mut String, &InkPoint) -> fmt::Result,
) -> fmt::Result {
    for (i, p) in points.iter().enumerate() {
        if i > 0 {
            svg.push(' ');
        }
        push(svg, p)?;
    }
    svg.push('"');
    Ok(())
}

fn push_stroke(svg: &mut String, stroke: &Stroke, at: At) -> fmt::Result {
    let Stroke { style, points, .. } = stroke;
    svg.push_str(r#"<path d=""#);
    push_path_data(svg, &ductus_ink::outline(points, style));
    write!(svg, r#"" fill="{}""#, style.color.to_hex())?;
    if style.color.a < 1.0 {
        write!(svg, r#" fill-opacity="{}""#, n3(style.color.a.into()))?;
    }
    let tool = match style.tool {
        Tool::Pen => "pen",
        Tool::Highlighter => "highlighter",
    };
    write!(
        svg,
        r#" dx:tool="{tool}" dx:width="{}"{at}"#,
        n3(style.width)
    )?;
    if style.pattern != LinePattern::Solid {
        write!(svg, r#" dx:line="{}""#, style.pattern.name())?;
    }
    let t0 = points.first().map_or(0, |p| p.t);
    svg.push_str(r#" dx:ink=""#);
    push_points(svg, points, |svg, p| {
        let (x, y, pressure, t) = (
            n2(p.x),
            n2(p.y),
            n3(p.pressure.into()),
            p.t.wrapping_sub(t0),
        );
        write!(svg, "{x},{y},{pressure},{t}")
    })?;
    if points.iter().any(|p| p.tilt_x != 0.0 || p.tilt_y != 0.0) {
        svg.push_str(r#" dx:tilt=""#);
        push_points(svg, points, |svg, p| {
            let (x, y) = (n2(p.tilt_x.into()), n2(p.tilt_y.into()));
            write!(svg, "{x},{y}")
        })?;
    }
    svg.push_str("/>\n");
    Ok(())
}

/// Big pages are written on several threads: saving happens while the user waits.
fn push_strokes(svg: &mut String, strokes: &[&Stroke], doc: &Document) -> fmt::Result {
    let points: usize = strokes.iter().map(|s| s.points.len()).sum();
    let threads = match points {
        0..20_000 => 1,
        _ => std::thread::available_parallelism().map_or(1, usize::from),
    };
    let write = |svg: &mut String, strokes: &[&Stroke]| {
        let mut strokes = strokes.iter();
        strokes.try_for_each(|s| push_stroke(svg, s, At(doc.moment(s.id))))
    };
    if threads == 1 {
        return write(svg, strokes);
    }
    std::thread::scope(|scope| {
        let workers: Vec<_> = strokes
            .chunks(strokes.len().div_ceil(threads))
            .map(|chunk| {
                scope.spawn(move || {
                    let mut part = String::new();
                    write(&mut part, chunk).map(|()| part)
                })
            })
            .collect();
        for worker in workers {
            svg.push_str(&worker.join().expect("writing a stroke cannot panic")?);
        }
        Ok(())
    })
}

fn push_math(svg: &mut String, math: &MathBox, at: At) -> fmt::Result {
    write!(
        svg,
        r#"<g dx:math="{}" dx:src="{}" dx:x="{}" dx:y="{}" dx:width="{}" dx:height="{}" dx:scale="{}"{}{at} fill="{}">"#,
        escape(&math.syntax),
        escape(&math.source),
        n2(math.x),
        n2(math.y),
        n2(math.width),
        n2(math.height),
        n3(math.scale),
        Angle(math.angle),
        math.color.to_hex()
    )?;
    for (path, _) in ductus_math::outlines(math) {
        svg.push_str(r#"<path d=""#);
        push_path_data(svg, &path);
        svg.push_str(r#""/>"#);
    }
    svg.push_str("</g>\n");
    Ok(())
}

fn push_text(svg: &mut String, text: &TextBox, at: At) -> fmt::Result {
    writeln!(
        svg,
        r#"<foreignObject {} dx:text="{}" dx:scale="{}"{at}><div xmlns="http://www.w3.org/1999/xhtml" style="font-family:sans-serif;font-size:{}px;line-height:1.3">{}</div></foreignObject>"#,
        Turned(item_box(ItemRef::Text(text)).0, text.angle),
        escape(&text.markdown),
        n3(text.scale),
        n2(TextBox::FONT_SIZE * text.scale),
        markdown_html(&text.markdown).trim_end()
    )
}

fn push_image(svg: &mut String, image: &Image, page: &PageFile, at: At) -> fmt::Result {
    svg.push_str(r#"<image href=""#);
    match page.pictures.get(&image.source) {
        Some(png) => {
            svg.push_str(PNG_DATA);
            BASE64.encode_string(png, svg);
        }
        None => svg.push_str(&escape(&image.source)),
    }
    writeln!(
        svg,
        r#"" dx:src="{}" {}{at} preserveAspectRatio="none"/>"#,
        escape(&image.source),
        Turned(item_box(ItemRef::Image(image)).0, image.angle)
    )
}

/// In stacking order, bottom first; within a run of ink, highlights beneath, as the app draws them.
fn push_items(svg: &mut String, page: &PageFile) -> fmt::Result {
    let items = page.document.items();
    let is_ink = |i: &ItemRef| matches!(i, ItemRef::Stroke(_));
    for run in items.chunk_by(|a, b| is_ink(a) && is_ink(b)) {
        let at = At(page.document.moment(run[0].id()));
        match run[0] {
            ItemRef::Image(image) => push_image(svg, image, page, at)?,
            ItemRef::Math(math) => push_math(svg, math, at)?,
            ItemRef::Text(text) => push_text(svg, text, at)?,
            ItemRef::Stroke(_) => {
                for tool in [Tool::Highlighter, Tool::Pen] {
                    let strokes = run.iter().filter_map(|i| match i {
                        ItemRef::Stroke(s) if s.style.tool == tool => Some(*s),
                        _ => None,
                    });
                    push_strokes(svg, &strokes.collect::<Vec<_>>(), &page.document)?;
                }
            }
        }
    }
    Ok(())
}

/// A sheet and its pattern.
fn push_sheet(svg: &mut String, doc: &Document, sheet: Rect, patterned: bool) -> fmt::Result {
    let settings = doc.settings();
    let bg = &settings.background;
    write!(
        svg,
        r#"<rect {} fill="{}"/>"#,
        Place(sheet),
        bg.paper.to_hex()
    )?;
    if !patterned {
        return Ok(());
    }
    // Shifted as a whole, so the pattern starts where the app starts it.
    let ruling = settings.ruling((sheet.x0, sheet.y0, sheet.x1, sheet.y1));
    let (x0, y0, x1, y1) = ruling.area;
    let ruled = matches!(
        bg.pattern,
        PatternStyle::Lined | PatternStyle::Cornell | PatternStyle::Music
    );
    let (ox, oy) = (
        ruling.origin.0,
        ruling.origin.1 - f64::from(u8::from(ruled)),
    );
    write!(
        svg,
        r#"<rect x="{}" y="{}" width="{}" height="{}" transform="translate({},{})" fill="url(#dx-pattern)"/>"#,
        n2(x0 - ox),
        n2(y0 - oy),
        n2(x1 - x0),
        n2((y1 - y0).max(0.0)),
        n2(ox),
        n2(oy)
    )?;
    for (x0, y0, x1, y1) in ruling.marks {
        write!(
            svg,
            r#"<path d="M{},{}L{},{}" stroke="{}" stroke-width="0.8"/>"#,
            n2(x0),
            n2(y0),
            n2(x1),
            n2(y1),
            ductus_core::MARGIN_LINE.to_hex()
        )?;
    }
    Ok(())
}

/// Recognized handwriting as invisible text over the ink, like OCR text in scans.
fn push_recognized(svg: &mut String, page: &PageFile) -> fmt::Result {
    if page.recognized.is_empty() {
        return Ok(());
    }
    svg.push_str(r#"<g dx:layer="recognized" fill-opacity="0" font-family="sans-serif">"#);
    for line in &page.recognized {
        let (x, y, w, h) = line.rect;
        write!(
            svg,
            r#"<text x="{}" y="{}" font-size="{}" textLength="{}" lengthAdjust="spacingAndGlyphs" dx:key="{}" dx:x="{}" dx:y="{}" dx:w="{}" dx:h="{}""#,
            n2(x),
            n2(y + h * 0.8),
            n2((h * 0.8).max(1.0)),
            n2(w.max(1.0)),
            escape(&line.key),
            n2(x),
            n2(y),
            n2(w),
            n2(h)
        )?;
        if let Some(lang) = &line.lang {
            write!(svg, r#" dx:lang="{}""#, escape(lang))?;
        }
        if !line.ink.is_empty() {
            write!(svg, r#" dx:strokes="{}""#, fingerprints(&line.ink))?;
        }
        write!(svg, ">{}</text>", escape(&line.text).replace('>', "&gt;"))?;
    }
    svg.push_str("</g>\n");
    Ok(())
}

fn push_page(svg: &mut String, page: &PageFile) -> fmt::Result {
    let doc = &page.document;
    let settings = doc.settings();
    let bg = &settings.background;
    let (mut sheets, area) = areas(doc);
    write!(
        svg,
        r#"<?xml version="1.0" encoding="UTF-8"?>
<svg xmlns="{SVG_NS}" xmlns:dx="{DX_NS}" dx:version="{FORMAT_VERSION}" dx:id="{}""#,
        escape(&page.id)
    )?;
    match settings.kind {
        PageKind::Endless => svg.push_str(r#" dx:kind="endless""#),
        PageKind::Paper { size, orientation } => {
            let orientation = match orientation {
                Orientation::Portrait => "portrait",
                Orientation::Landscape => "landscape",
            };
            let size = size.name();
            write!(
                svg,
                r#" dx:kind="paper" dx:paper="{size}" dx:orientation="{orientation}""#
            )?;
        }
        PageKind::Pdf => {
            let sizes = doc.pdf_sheets().iter();
            let sizes: Vec<String> = sizes
                .map(|&(w, h)| format!("{},{}", n2(w), n2(h)))
                .collect();
            write!(
                svg,
                r#" dx:kind="pdf" dx:pdf="{}" dx:sheets="{}""#,
                escape(page.pdf.as_deref().unwrap_or("source.pdf")),
                sizes.join(" ")
            )?;
        }
    }
    write!(
        svg,
        r#" dx:pattern="{}" dx:spacing="{}" dx:paper-color="{}" dx:pattern-color="{}""#,
        bg.pattern.name(),
        n3(bg.spacing),
        bg.paper.to_hex(),
        bg.ink.to_hex()
    )?;
    // Physical size for paper pages, so viewers and printers use real dimensions.
    let (w, h) = (area.width(), area.height());
    if sheets.is_empty() {
        write!(svg, r#" width="{}" height="{}""#, n2(w), n2(h))?;
        sheets.push(area);
    } else {
        let (w, h) = (n2(w / UNITS_PER_MM), n2(h / UNITS_PER_MM));
        write!(svg, r#" width="{w}mm" height="{h}mm""#)?;
    }
    writeln!(
        svg,
        r#" viewBox="{} {} {} {}">"#,
        n2(area.x0),
        n2(area.y0),
        n2(w),
        n2(h)
    )?;

    // PDF pages show the PDF instead of a pattern.
    let patterned = bg.pattern != PatternStyle::Blank && settings.kind != PageKind::Pdf;
    if let Some(def) = pattern_def(bg).filter(|_| patterned) {
        writeln!(svg, "<defs>{def}</defs>")?;
    }
    svg.push_str(r#"<g dx:layer="paper">"#);
    for sheet in sheets {
        push_sheet(svg, doc, sheet, patterned)?;
    }
    svg.push_str("</g>\n<g dx:layer=\"items\">\n");
    push_items(svg, page)?;
    svg.push_str("</g>\n");
    push_recognized(svg, page)?;
    if !doc.bookmarks().is_empty() {
        svg.push_str(r#"<g dx:layer="bookmarks">"#);
        for b in doc.bookmarks() {
            let (title, x, y) = (escape(&b.title), n2(b.x), n2(b.y));
            write!(svg, r#"<g dx:bookmark="{title}" dx:x="{x}" dx:y="{y}"/>"#)?;
        }
        svg.push_str("</g>\n");
    }
    svg.push_str("</svg>\n");
    Ok(())
}
