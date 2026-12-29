//! Standard /Ink and /Highlight annotations with an appearance stream, so every reader shows
//! the ink.
//! Saves append one incremental update and keep the original bytes.

use crate::content::{fill, numbers};
use crate::tree::{
    PageGeometry, PageParts, number, number_at, page_ids, rect_object, resolve, saved, text_at,
};
use crate::{Error, engine};
use ductus_core::{
    InkPoint, LinePattern, Moment, Rgba, Stroke, StrokeId, StrokeStyle, Tool, UNITS_PER_POINT,
    fnv1a,
};
use kurbo::{Point, Shape};
use lopdf::{Dictionary, Document, IncrementalDocument, Object, ObjectId, Stream, dictionary};

/// How far a highlight over text reaches past its points, by its width.
const TEXT_HIGHLIGHT_REACH: f64 = 0.35;
const KEY_INK: &[u8] = b"DuctusInk";
/// It keeps places in steps of a thousandth of a unit.
pub const INK_STEPS: f64 = 1000.0;
const KEY_TILT: &[u8] = b"DuctusTilt";
const KEY_TOOL: &[u8] = b"DuctusTool";
const KEY_WIDTH: &[u8] = b"DuctusWidth";
const KEY_LINE: &[u8] = b"DuctusLine";
/// On an annotation: when it was written, during a recording.
const KEY_AT: &[u8] = b"DuctusAt";
/// On an annotation of a page that has more than ink: its place in the stack, from the bottom.
/// Other readers show ink on top.
const KEY_ORDER: &[u8] = b"DuctusOrder";
/// In the trailer: the length of the file before our update.
pub(crate) const KEY_BASE: &[u8] = b"DuctusBase";

mod bookmarks;
mod lines;
mod objects;
pub use bookmarks::{PageBookmark, add_bookmarks};
pub use lines::ReadLine;
pub use objects::PlacedObject;

#[derive(Debug, Clone)]
pub struct PageInk {
    pub page: usize,
    /// Its place in the stack, among ink and objects alike.
    pub order: usize,
    pub stroke: Stroke,
    pub at: Option<Moment>,
}

/// An annotation's /C color, opaque; black without one.
fn color_of(dict: &Dictionary) -> Rgba {
    let values: Vec<f64> = dict
        .get(b"C")
        .and_then(Object::as_array)
        .map(|a| a.iter().filter_map(number).collect())
        .unwrap_or_default();
    match values[..] {
        [r, g, b] => Rgba::rgb(r as f32, g as f32, b as f32),
        _ => Rgba::BLACK,
    }
}

fn moment(dict: &Dictionary) -> Option<Moment> {
    text_at(dict, KEY_AT)?.parse().ok()
}

fn set_moment(annot: &mut Dictionary, at: Option<Moment>) {
    if let Some(at) = at {
        annot.set(KEY_AT, Object::string_literal(at.to_string()));
    }
}

fn order(dict: &Dictionary) -> usize {
    number_at(dict, KEY_ORDER).map_or(0, |v| v as usize)
}

fn color_object(c: Rgba) -> Vec<Object> {
    vec![c.r.into(), c.g.into(), c.b.into()]
}

/// "x,y,pressure,time" per point.
fn ink_string(points: &[InkPoint]) -> String {
    let t0 = points.first().map_or(0, |p| p.t);
    // Halves away from zero, as fingerprints of strokes round them.
    let place = |v: f64| (v * INK_STEPS).round() / INK_STEPS;
    let point = |p: &InkPoint| {
        let values = [
            place(p.x),
            place(p.y),
            f64::from(p.pressure),
            f64::from(p.t.wrapping_sub(t0)),
        ];
        numbers(&values).replace(' ', ",")
    };
    points.iter().map(point).collect::<Vec<_>>().join(" ")
}

/// "x,y" per point; None for a pen that doesn't tell.
fn tilt_string(points: &[InkPoint]) -> Option<String> {
    let tilt = |p: &InkPoint| [p.tilt_x, p.tilt_y].map(f64::from);
    points.iter().any(|p| tilt(p) != [0.0; 2]).then(|| {
        let tilts = points.iter().map(|p| numbers(&tilt(p)).replace(' ', ","));
        tilts.collect::<Vec<_>>().join(" ")
    })
}

fn parse_ink(ink: &str, tilt: &str) -> Vec<InkPoint> {
    let mut tilts = tilt.split_whitespace().map(|pair| {
        let (x, y) = pair.split_once(',')?;
        Some((x.parse().ok()?, y.parse().ok()?))
    });
    ink.split_whitespace()
        .filter_map(|point| {
            let (tilt_x, tilt_y) = tilts.next().flatten().unwrap_or((0.0, 0.0));
            let mut values = point.split(',');
            Some(InkPoint {
                x: values.next()?.parse().ok()?,
                y: values.next()?.parse().ok()?,
                pressure: values.next()?.parse().ok()?,
                t: values.next()?.parse().ok()?,
                tilt_x,
                tilt_y,
            })
        })
        .collect()
}

/// The page's annotations as listed, each with its dictionary.
fn page_annotations(doc: &Document, page: ObjectId) -> Vec<(&Object, Option<&Dictionary>)> {
    let annots = doc
        .get_dictionary(page)
        .ok()
        .and_then(|d| resolve(doc, d.get(b"Annots").ok()?)?.as_array().ok());
    annots
        .into_iter()
        .flatten()
        .map(|entry| (entry, resolve(doc, entry).and_then(|o| o.as_dict().ok())))
        .collect()
}

fn is_ours(annotation: &(&Object, Option<&Dictionary>)) -> bool {
    annotation
        .1
        .is_some_and(|d| d.has(KEY_INK) || d.has(objects::KEY_DRAWN))
}

/// The page's annotations without ours, if there were any of ours.
fn without_ours(doc: &Document, page: ObjectId) -> (Vec<Object>, bool) {
    let all = page_annotations(doc, page);
    let kept = all.iter().filter(|a| !is_ours(a)).map(|a| a.0.clone());
    let kept: Vec<Object> = kept.collect();
    let had_ours = kept.len() < all.len();
    (kept, had_ours)
}

fn read_stroke(dict: &Dictionary) -> Option<Stroke> {
    let tilt = text_at(dict, KEY_TILT).unwrap_or_default();
    let points = parse_ink(&text_at(dict, KEY_INK)?, &tilt);
    let tool = match text_at(dict, KEY_TOOL).as_deref() {
        Some("highlighter") => Tool::Highlighter,
        _ => Tool::Pen,
    };
    let style = StrokeStyle {
        tool,
        color: Rgba {
            a: number_at(dict, b"CA").unwrap_or(1.0) as f32,
            ..color_of(dict)
        },
        width: number_at(dict, KEY_WIDTH).unwrap_or(3.0),
        pattern: text_at(dict, KEY_LINE)
            .and_then(|name| LinePattern::from_name(&name))
            .unwrap_or_default(),
    };
    (!points.is_empty()).then_some(Stroke {
        id: StrokeId(0),
        style,
        points,
    })
}

/// What Ductus wrote into a PDF.
#[derive(Debug, Default)]
pub struct Saved {
    pub ink: Vec<PageInk>,
    pub objects: Vec<PlacedObject>,
    pub lines: Vec<ReadLine>,
    pub bookmarks: Vec<PageBookmark>,
    /// Changes when pages are added, removed, moved or turned, but not when they are written on.
    pub page_order: u64,
}

/// What Ductus wrote into the PDF.
pub fn read_notes(bytes: &[u8]) -> Result<Saved, Error> {
    Ok(notes(&Document::load_mem(bytes)?))
}

/// What Ductus wrote into the PDF, and the PDF without it: the canvas draws it itself.
pub fn read_saved(bytes: Vec<u8>) -> Result<(Saved, Vec<u8>), Error> {
    let mut doc = Document::load_mem(&bytes)?;
    let notes = notes(&doc);
    let plain = match strip(&mut doc)? {
        true => saved(&mut doc)?,
        false => bytes,
    };
    Ok((notes, plain))
}

fn notes(doc: &Document) -> Saved {
    let mut out = Saved {
        bookmarks: bookmarks::read(doc),
        page_order: page_order(doc),
        ..Saved::default()
    };
    for (index, page) in page_ids(doc).into_iter().enumerate() {
        for dict in page_annotations(doc, page).iter().filter_map(|a| a.1) {
            let stroke = read_stroke(dict);
            out.ink.extend(stroke.map(|stroke| PageInk {
                page: index,
                order: order(dict),
                stroke,
                at: moment(dict),
            }));
        }
        out.objects.extend(objects::read(doc, page, index));
        out.lines.extend(lines::read(doc, page, index));
    }
    out
}

fn page_order(doc: &Document) -> u64 {
    let pages = page_ids(doc).into_iter().flat_map(|id| {
        let rotate = PageGeometry::of(doc, id).rotate;
        format!("{id:?} {rotate} ").into_bytes()
    });
    fnv1a(pages)
}

/// Takes out what Ductus wrote; false if there was nothing.
fn strip(doc: &mut Document) -> Result<bool, Error> {
    let mut changed = bookmarks::strip_bookmarks(doc)?;
    for page in page_ids(doc) {
        let (kept, true) = without_ours(doc, page) else {
            continue;
        };
        let parts = objects::undrawn(doc, page);
        let dict = doc.get_dictionary_mut(page)?;
        if let Some(parts) = parts {
            parts.write(dict);
        }
        dict.set("Annots", kept);
        changed = true;
    }
    Ok(changed)
}

/// A PDF and the update to append to it.
struct Update {
    prev: Document,
    new: Document,
}

impl Update {
    fn of(prev: Document) -> Self {
        let new = Document::new_from_prev(&prev);
        Self { prev, new }
    }

    /// The object in the update, copied there first if it isn't yet.
    fn dictionary(&mut self, id: ObjectId) -> Result<&mut Dictionary, Error> {
        if !self.new.has_object(id) {
            let old = self.prev.get_object(id)?.clone();
            self.new.set_object(id, old);
        }
        Ok(self.new.get_dictionary_mut(id)?)
    }

    fn save(self, base: &[u8]) -> Result<Vec<u8>, Error> {
        let mut whole = IncrementalDocument::create_from(base.to_vec(), self.prev);
        whole.new_document = self.new;
        let mut out = Vec::with_capacity(base.len() + 64 * 1024);
        whole.save_to(&mut out)?;
        Ok(out)
    }
}

/// The PDF our update was appended to, or all of it when something else follows.
fn load_base(bytes: &[u8]) -> Result<(&[u8], Document), Error> {
    let doc = Document::load_mem(bytes)?;
    let base = number_at(&doc.trailer, KEY_BASE).map_or(0, |b| b as usize);
    if base == 0 || base >= bytes.len() {
        return Ok((bytes, doc));
    }
    let (head, tail) = bytes.split_at(base);
    let updates = tail.windows(5).filter(|w| w == b"%%EOF").count();
    if updates == 1 && head.trim_ascii_end().ends_with(b"%%EOF") {
        Ok((head, Document::load_mem(head)?))
    } else {
        Ok((bytes, doc))
    }
}

/// The corners of a highlight laid over a line of text, as /QuadPoints lists them; None for any
/// other stroke. Its ends are round and reach past its points by that much.
fn text_highlight(stroke: &Stroke) -> Option<[Point; 4]> {
    let [a, b] = stroke.points[..] else {
        return None;
    };
    let style = &stroke.style;
    let level = (a.y - b.y).abs() < 0.01 && a.x <= b.x;
    if style.tool != Tool::Highlighter || style.pattern != LinePattern::Solid || !level {
        return None;
    }
    let (reach, half) = (style.width * TEXT_HIGHLIGHT_REACH, style.width / 2.0);
    let (x0, x1, y0, y1) = (a.x - reach, b.x + reach, a.y - half, a.y + half);
    Some([(x0, y0), (x1, y0), (x0, y1), (x1, y1)].map(Point::from))
}

fn add_ink(
    doc: &mut Document,
    page: ObjectId,
    geometry: &PageGeometry,
    PageInk {
        stroke, at, order, ..
    }: &PageInk,
    ordered: bool,
) -> Option<Object> {
    let to_user = geometry.to_user();
    let outline = to_user * ductus_ink::outline(&stroke.points, &stroke.style);
    if outline.elements().is_empty() {
        return None;
    }
    let rect = rect_object(outline.bounding_box().inflate(1.0, 1.0));
    let color = stroke.style.color;
    let highlighter = stroke.style.tool == Tool::Highlighter;

    let mut state = dictionary! { "Type" => "ExtGState", "ca" => color.a, "CA" => color.a };
    if highlighter {
        // Text under a highlight stays dark in every viewer.
        state.set("BM", "Multiply");
    }
    let mut content = String::from("q /GS0 gs\n");
    fill(&mut content, &outline, color);
    content.push_str("Q\n");
    let appearance = dictionary! {
        "Type" => "XObject",
        "Subtype" => "Form",
        "BBox" => rect.clone(),
        "Resources" => dictionary! { "ExtGState" => dictionary! { "GS0" => state } },
    };
    let appearance = doc.add_object(Stream::new(appearance, content.into_bytes()));

    // The pen path for readers that rebuild ink from /InkList.
    let ink_list: Vec<Object> = stroke
        .points
        .iter()
        .map(|p| to_user * Point::new(p.x, p.y))
        .flat_map(|p| [p.x.into(), p.y.into()])
        .collect();
    let mut annot = dictionary! {
        "Type" => "Annot",
        "Rect" => rect,
        "C" => color_object(color),
        "CA" => color.a,
        "BS" => dictionary! { "W" => stroke.style.width / UNITS_PER_POINT },
        "F" => 4, // printable
        "P" => page,
        "AP" => dictionary! { "N" => appearance },
        "T" => Object::string_literal("Ductus"),
        KEY_INK => Object::string_literal(ink_string(&stroke.points)),
        KEY_TOOL => if highlighter { "highlighter" } else { "pen" },
        KEY_WIDTH => stroke.style.width,
    };
    match text_highlight(stroke) {
        // Other readers then know which words are marked.
        Some(corners) => {
            let corners = corners.map(|p| to_user * p);
            let quad: Vec<Object> = corners
                .iter()
                .flat_map(|p| [p.x, p.y])
                .map(Object::from)
                .collect();
            annot.set("Subtype", "Highlight");
            annot.set("QuadPoints", quad);
        }
        None => {
            annot.set("Subtype", "Ink");
            annot.set("InkList", vec![ink_list.into()]);
        }
    }
    if let Some(tilt) = tilt_string(&stroke.points) {
        annot.set(KEY_TILT, Object::string_literal(tilt));
    }
    if stroke.style.pattern != LinePattern::Solid {
        annot.set(KEY_LINE, stroke.style.pattern.name());
    }
    set_moment(&mut annot, *at);
    if ordered {
        annot.set(KEY_ORDER, *order as i64);
    }
    Some(doc.add_object(annot).into())
}

/// What is written into a PDF.
#[derive(Default)]
pub struct Additions<'a> {
    pub ink: &'a [PageInk],
    pub objects: &'a [PlacedObject],
    pub lines: &'a [ReadLine],
    pub bookmarks: &'a [PageBookmark],
    /// A PDF with the text boxes laid out, on the pages `text_pages_in_place` names;
    /// without it they are set in plain Helvetica.
    pub text_layer: &'a [u8],
}

/// They replace the ones saved before, in one update.
pub fn write_annotations(bytes: &[u8], additions: &Additions) -> Result<Vec<u8>, Error> {
    let (base, prev) = load_base(bytes)?;
    let mut pdf = Update::of(prev);
    let pages = page_ids(&pdf.prev);
    let on_page = |index: usize| {
        let mut on_page: Vec<&PlacedObject> = additions.objects.iter().collect();
        on_page.retain(|o| o.page == index);
        on_page.sort_by_key(|o| o.order);
        on_page
    };
    let mut text_forms = match additions.text_layer {
        [] => Vec::new(),
        layer => crate::overlay::add_page_forms(&mut pdf.new, layer)?,
    };
    let runs = (0..pages.len()).map(|index| objects::text_forms_needed(&on_page(index)));
    if text_forms.len() != runs.sum::<usize>() {
        text_forms.clear();
    }
    let mut text_forms = text_forms.into_iter();
    for (index, page) in pages.into_iter().enumerate() {
        let ink = additions.ink.iter().filter(|i| i.page == index);
        let ink: Vec<&PageInk> = ink.collect();
        let objects = on_page(index);
        let lines = additions.lines.iter().filter(|l| l.page == index);
        let (mut annots, had_ours) = without_ours(&pdf.prev, page);
        let had_lines = pdf.prev.get_dictionary(page)?.has(lines::KEY_LINES);
        if !had_ours && !had_lines && ink.is_empty() && objects.is_empty() {
            continue;
        }
        let geometry = PageGeometry::of(&pdf.prev, page);
        annots.extend(
            ink.into_iter()
                .filter_map(|s| add_ink(&mut pdf.new, page, &geometry, s, !objects.is_empty())),
        );
        let mut parts = objects::undrawn(&pdf.prev, page);
        if !objects.is_empty() {
            let parts = parts.get_or_insert_with(|| PageParts::of(&pdf.prev, page));
            let new = &mut pdf.new;
            annots.extend(objects::add_objects(
                new,
                page,
                parts,
                &geometry,
                &objects,
                &mut text_forms,
            ));
        }
        let dict = pdf.dictionary(page)?;
        if let Some(parts) = parts {
            parts.write(dict);
        }
        dict.set("Annots", annots);
        lines::set_lines(dict, lines);
    }
    bookmarks::set_bookmarks(&mut pdf, additions.bookmarks)?;
    pdf.new.trailer.set(KEY_BASE, base.len() as i64);
    pdf.save(base)
}

/// The PDF without what Ductus wrote, its other annotations part of its pages.
pub fn flatten(bytes: Vec<u8>) -> Result<Vec<u8>, Error> {
    let (_, plain) = read_saved(bytes)?;
    let document = engine()?.load_pdf_from_byte_vec(plain, None)?;
    for mut page in document.pages().iter() {
        page.flatten()?;
    }
    Ok(document.save_to_bytes()?)
}

#[cfg(test)]
mod tests;
