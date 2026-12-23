//! Text boxes, formulas and pictures on a PDF written in place. They are drawn into the page
//! itself, as an export does: many readers and editors skip text annotations. A hidden
//! annotation per object keeps what Ductus needs to edit it again, and names the content stream
//! that draws it, which is taken out again when Ductus opens or saves the PDF.

use super::{PageGeometry, fmt, number, path_ops, text};
use crate::overlay::PageForm;
use crate::pictures::{dictionary as dictionary_at, draw_ops, own_resources, page_contents};
use crate::{Error, PdfImage};
use ductus_core::{Image, MathBox, StrokeId, TextBox, UNITS_PER_POINT};
use kurbo::{BezPath, PathEl, Point, Rect};
use lopdf::content::{Content, Operation};
use lopdf::{Dictionary, Document, Object, ObjectId, Stream, StringFormat, dictionary};

pub(super) const KEY_OBJECT: &str = "DuctusObject";
const KEY_SOURCE: &str = "DuctusSource";
const KEY_SYNTAX: &str = "DuctusSyntax";
const KEY_SCALE: &str = "DuctusScale";
/// Where it sits on its page, in document units: "x y width height".
const KEY_BOX: &str = "DuctusBox";
/// On an annotation: the content stream of the page that draws the object.
const KEY_DRAWN: &str = "DuctusDrawn";
/// On an annotation: a picture's image.
const KEY_IMAGE: &str = "DuctusImage";
/// Marks the stream before the page's own content, which only saves the graphics state.
const KEY_WRAP: &str = "DuctusWrap";
const XOBJECT_PREFIX: &str = "DxObject";
/// Hidden and not viewed: the page content shows the object already.
const HIDDEN: i64 = 2 | 32;

#[derive(Debug, Clone, PartialEq)]
pub enum PageObject {
    Text(TextBox),
    Math(MathBox),
    /// A picture and its PNG.
    Picture(Image, Vec<u8>),
}

/// An object on a page of the PDF, in that page's document units.
#[derive(Debug, Clone, PartialEq)]
pub struct PlacedObject {
    pub page: usize,
    pub object: PageObject,
}

impl PageObject {
    pub fn rect(&self) -> Rect {
        let (x, y, w, h) = match self {
            PageObject::Text(t) => (t.x, t.y, t.width, t.height),
            PageObject::Math(m) => (m.x, m.y, m.width, m.height),
            PageObject::Picture(i, _) => (i.x, i.y, i.width, i.height),
        };
        Rect::new(x, y, x + w, y + h)
    }

    pub fn moved(mut self, dx: f64, dy: f64) -> Self {
        match &mut self {
            PageObject::Text(t) => (t.x, t.y) = (t.x + dx, t.y + dy),
            PageObject::Math(m) => (m.x, m.y) = (m.x + dx, m.y + dy),
            PageObject::Picture(i, _) => (i.x, i.y) = (i.x + dx, i.y + dy),
        }
        self
    }
}

fn literal(s: &str) -> Object {
    Object::String(s.as_bytes().to_vec(), StringFormat::Literal)
}

/// A PDF text string: UTF-16 with a byte order mark reads right in every reader.
fn text_string(s: &str) -> Object {
    let mut bytes = vec![0xfe, 0xff];
    bytes.extend(s.encode_utf16().flat_map(u16::to_be_bytes));
    Object::String(bytes, StringFormat::Hexadecimal)
}

fn string_value(dict: &Dictionary, key: &str) -> Option<String> {
    dict.get(key.as_bytes()).ok().and_then(text)
}

/// The text without Markdown marks and tags, for readers that only show plain text.
fn plain_text(markdown: &str) -> String {
    markdown
        .lines()
        .map(|line| {
            let line = line.trim_start_matches('#').trim_start();
            let line = match line.strip_prefix("- ").or_else(|| line.strip_prefix("* ")) {
                Some(rest) => format!("\u{2022} {rest}"),
                None => line.to_owned(),
            };
            let mut out = String::new();
            let mut in_tag = false;
            let mut chars = line.chars().peekable();
            while let Some(c) = chars.next() {
                match c {
                    '<' => in_tag = true,
                    '>' if in_tag => in_tag = false,
                    _ if in_tag => {}
                    '\\' => out.extend(chars.next()),
                    '*' | '_' if chars.peek() == Some(&c) => {
                        chars.next();
                    }
                    _ => out.push(c),
                }
            }
            out
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Helvetica's built-in encoding; anything else shows as "?" in other readers.
fn win_ansi(c: char) -> u8 {
    match c {
        ' '..='~' => c as u8,
        '\u{a0}'..='\u{ff}' => c as u32 as u8,
        '\u{2022}' => 0x95,
        '\u{2013}' => 0x96,
        '\u{2014}' => 0x97,
        '\u{2018}' => 0x91,
        '\u{2019}' => 0x92,
        '\u{201c}' => 0x93,
        '\u{201d}' => 0x94,
        '\u{20ac}' => 0x80,
        _ => b'?',
    }
}

/// Lines that fit `chars` characters, broken at spaces where possible.
fn wrap(text: &str, chars: usize) -> Vec<String> {
    let chars = chars.max(4);
    let mut out = Vec::new();
    for paragraph in text.lines() {
        let mut line = String::new();
        for word in paragraph.split(' ') {
            let fits = line.chars().count() + word.chars().count() < chars;
            if !line.is_empty() && !fits {
                out.push(std::mem::take(&mut line));
            }
            if !line.is_empty() {
                line.push(' ');
            }
            line.push_str(word);
        }
        out.push(line);
    }
    out
}

fn user_rect(geometry: &PageGeometry, rect: Rect) -> Rect {
    let corners = [
        Point::new(rect.x0, rect.y0),
        Point::new(rect.x1, rect.y0),
        Point::new(rect.x0, rect.y1),
        Point::new(rect.x1, rect.y1),
    ]
    .map(|p| geometry.to_user(p));
    corners
        .iter()
        .skip(1)
        .fold(Rect::from_points(corners[0], corners[0]), |r, p| {
            r.union_pt(*p)
        })
}

fn rect_object(r: Rect) -> Object {
    Object::Array(
        [r.x0, r.y0, r.x1, r.y1]
            .iter()
            .map(|v| Object::Real(*v as f32))
            .collect(),
    )
}

fn form(doc: &mut Document, bbox: Rect, resources: Dictionary, content: Vec<u8>) -> ObjectId {
    let dict = dictionary! {
        "Type" => "XObject",
        "Subtype" => "Form",
        "BBox" => rect_object(bbox),
        "Resources" => resources,
    };
    doc.add_object(Stream::new(dict, content))
}

fn text_appearance(doc: &mut Document, rect: Rect, t: &TextBox) -> ObjectId {
    let size = TextBox::FONT_SIZE * t.scale / UNITS_PER_POINT;
    let leading = size * 1.3;
    // Helvetica averages about half an em per character.
    let lines = wrap(
        &plain_text(&t.markdown),
        (rect.width() / (size * 0.5)) as usize,
    );
    let mut content = format!(
        "BT /F1 {} Tf 0.102 0.102 0.122 rg {} TL {} {} Td\n",
        fmt(size),
        fmt(leading),
        fmt(rect.x0),
        fmt(rect.y1 - size)
    )
    .into_bytes();
    for line in lines {
        content.push(b'(');
        for c in line.chars() {
            let b = win_ansi(c);
            if matches!(b, b'(' | b')' | b'\\') {
                content.push(b'\\');
            }
            content.push(b);
        }
        content.extend_from_slice(b") Tj T*\n");
    }
    content.extend_from_slice(b"ET\n");
    let font = dictionary! {
        "Type" => "Font",
        "Subtype" => "Type1",
        "BaseFont" => "Helvetica",
        "Encoding" => "WinAnsiEncoding",
    };
    let resources = dictionary! { "Font" => dictionary! { "F1" => font } };
    form(doc, rect, resources, content)
}

fn math_appearance(
    doc: &mut Document,
    geometry: &PageGeometry,
    rect: Rect,
    m: &MathBox,
) -> ObjectId {
    let mut content = String::new();
    for (path, color) in ductus_math::outlines(m) {
        let mapped: BezPath = path
            .elements()
            .iter()
            .map(|el| match *el {
                PathEl::MoveTo(a) => PathEl::MoveTo(geometry.to_user(a)),
                PathEl::LineTo(a) => PathEl::LineTo(geometry.to_user(a)),
                PathEl::QuadTo(a, b) => PathEl::QuadTo(geometry.to_user(a), geometry.to_user(b)),
                PathEl::CurveTo(a, b, c) => PathEl::CurveTo(
                    geometry.to_user(a),
                    geometry.to_user(b),
                    geometry.to_user(c),
                ),
                PathEl::ClosePath => PathEl::ClosePath,
            })
            .collect();
        content.push_str(&format!(
            "{} {} {} rg\n{}f\n",
            fmt(f64::from(color.r)),
            fmt(f64::from(color.g)),
            fmt(f64::from(color.b)),
            path_ops(&mapped)
        ));
    }
    form(doc, rect, Dictionary::new(), content.into_bytes())
}

/// The content stream each of our annotations names, where the page still has it. Another
/// program may have merged the streams: then the object is part of the page for good.
fn drawn_by(annot: &Dictionary) -> Option<&Object> {
    annot.get(KEY_DRAWN.as_bytes()).ok()
}

/// Takes what we drew out of the page's contents and resources again.
pub(super) fn remove_drawn(doc: &Document, page: ObjectId, dict: &mut Dictionary) {
    let annotations = super::page_annotations(doc, page);
    let drawn: Vec<&Object> = annotations
        .iter()
        .filter_map(|(entry, dict)| drawn_by(dict.or(entry.as_dict().ok())?))
        .collect();
    let contents = page_contents(doc, page);
    if !contents.iter().any(|c| drawn.contains(&c)) {
        return;
    }
    let wraps = |o: &Object| {
        o.as_reference()
            .and_then(|r| doc.get_object(r))
            .and_then(Object::as_stream)
            .is_ok_and(|s| s.dict.has(KEY_WRAP.as_bytes()))
    };
    let kept: Vec<Object> = contents
        .into_iter()
        .filter(|c| !drawn.contains(&c) && !wraps(c))
        .collect();
    dict.set("Contents", kept);
    let mut resources = own_resources(doc, page);
    let used = dictionary_at(doc, resources.get(b"XObject").ok());
    let xobjects: Dictionary = used
        .into_iter()
        .filter(|(name, _)| !name.starts_with(XOBJECT_PREFIX.as_bytes()))
        .collect();
    resources.set("XObject", xobjects);
    dict.set("Resources", resources);
}

/// Draws the objects on the page (already copied to `new`, without what we drew before) and
/// returns their annotations. The text boxes are on `text`, if it could be laid out.
pub(super) fn add_objects(
    prev: &Document,
    new: &mut Document,
    page: ObjectId,
    geometry: &PageGeometry,
    objects: &[&PlacedObject],
    text: Option<PageForm>,
) -> Result<Vec<Object>, Error> {
    let mut xobjects: Vec<(String, ObjectId)> = Vec::new();
    // Closes the state the stream before the page's own content saved.
    let mut operations = vec![Operation::new("Q", vec![])];
    let mut draw = |id: ObjectId, ops: &dyn Fn(&str) -> Vec<Operation>| {
        let name = format!("{XOBJECT_PREFIX}{}", xobjects.len());
        operations.extend(ops(&name));
        xobjects.push((name, id));
    };
    let mut annots = Vec::new();
    // In the order they lie on the page: pictures below, text on top.
    let order = |o: &PageObject| match o {
        PageObject::Picture(..) => 0,
        PageObject::Math(_) => 1,
        PageObject::Text(_) => 2,
    };
    let mut sorted: Vec<(usize, &PlacedObject)> = objects.iter().copied().enumerate().collect();
    sorted.sort_by_key(|(_, o)| order(&o.object));
    let as_is = |name: &str| {
        draw_ops(
            name,
            Point::ZERO,
            Point::new(1.0, 0.0),
            Point::new(0.0, 1.0),
        )
    };
    for (index, placed) in sorted {
        let local = placed.object.rect();
        if local.width() <= 0.0 || local.height() <= 0.0 {
            continue;
        }
        let rect = user_rect(geometry, local);
        let mut image = None;
        match &placed.object {
            PageObject::Text(_) if text.is_some() => {}
            PageObject::Text(t) => {
                let id = text_appearance(new, rect, t);
                draw(id, &as_is);
            }
            PageObject::Math(m) => {
                let id = math_appearance(new, geometry, rect, m);
                draw(id, &as_is);
            }
            PageObject::Picture(_, png) => {
                let Some(pixels) = PdfImage::from_png(png) else {
                    continue;
                };
                let id = pixels.add_to(new);
                let origin = geometry.to_user(Point::new(local.x0, local.y1));
                let right = geometry.to_user(Point::new(local.x1, local.y1));
                let top = geometry.to_user(Point::new(local.x0, local.y0));
                draw(id, &|name| {
                    draw_ops(
                        name,
                        origin,
                        (right - origin).to_point(),
                        (top - origin).to_point(),
                    )
                });
                image = Some(id);
            }
        }
        annots.push((index, annotation(page, rect, local, &placed.object, image)));
    }
    if let Some(form) = text {
        draw(form.id, &|name| form.ops(name, geometry));
    }

    let mut wrap = Dictionary::new();
    wrap.set(KEY_WRAP, true);
    let open = new.add_object(Stream::new(wrap, b"q".to_vec()));
    let ours = new.add_object(Stream::new(
        Dictionary::new(),
        Content { operations }.encode()?,
    ));
    // What `remove_drawn` left on the page, or the page as it was.
    let has_own = |key: &[u8]| new.get_dictionary(page).is_ok_and(|d| d.has(key));
    let mut contents = vec![Object::Reference(open)];
    contents.extend(match new.get_dictionary(page)?.get(b"Contents") {
        Ok(Object::Array(items)) => items.clone(),
        _ => page_contents(prev, page),
    });
    contents.push(Object::Reference(ours));
    let mut resources = if has_own(b"Resources") {
        match new.get_dictionary(page)?.get(b"Resources")? {
            Object::Dictionary(d) => d.clone(),
            _ => own_resources(prev, page),
        }
    } else {
        own_resources(prev, page)
    };
    let mut all = dictionary_at(prev, resources.get(b"XObject").ok());
    for (name, id) in xobjects {
        all.set(name, id);
    }
    resources.set("XObject", all);
    let dict = new.get_dictionary_mut(page)?;
    dict.set("Contents", contents);
    dict.set("Resources", resources);

    // Read back in the order they were given.
    annots.sort_by_key(|(index, _)| *index);
    Ok(annots
        .into_iter()
        .map(|(_, mut annot)| {
            annot.set(KEY_DRAWN, ours);
            Object::Reference(new.add_object(annot))
        })
        .collect())
}

/// The hidden annotation that keeps the object editable.
fn annotation(
    page: ObjectId,
    rect: Rect,
    local: Rect,
    object: &PageObject,
    image: Option<ObjectId>,
) -> Dictionary {
    let mut annot = dictionary! {
        "Type" => "Annot",
        "Rect" => rect_object(rect),
        "F" => HIDDEN,
        "P" => page,
        "T" => literal("Ductus"),
        KEY_BOX => literal(&format!(
            "{} {} {} {}",
            fmt(local.x0),
            fmt(local.y0),
            fmt(local.width()),
            fmt(local.height())
        )),
    };
    match object {
        PageObject::Text(t) => {
            let size = TextBox::FONT_SIZE * t.scale / UNITS_PER_POINT;
            annot.set("Subtype", "FreeText");
            annot.set("Contents", text_string(&plain_text(&t.markdown)));
            annot.set("DA", literal(&format!("/Helv {} Tf 0 g", fmt(size))));
            annot.set(KEY_OBJECT, "text");
            annot.set(KEY_SOURCE, literal(&t.markdown));
            annot.set(KEY_SCALE, Object::Real(t.scale as f32));
        }
        PageObject::Math(m) => {
            annot.set("Subtype", "Stamp");
            annot.set("Name", "Formula");
            annot.set("Contents", text_string(&m.source));
            annot.set(
                "C",
                Object::Array(vec![
                    Object::Real(m.color.r),
                    Object::Real(m.color.g),
                    Object::Real(m.color.b),
                ]),
            );
            annot.set(KEY_OBJECT, "math");
            annot.set(KEY_SOURCE, literal(&m.source));
            annot.set(KEY_SYNTAX, Object::Name(m.syntax.as_bytes().to_vec()));
            annot.set(KEY_SCALE, Object::Real(m.scale as f32));
        }
        PageObject::Picture(picture, _) => {
            annot.set("Subtype", "Stamp");
            annot.set("Name", "Picture");
            annot.set(KEY_OBJECT, "picture");
            annot.set(KEY_SOURCE, literal(&picture.source));
            if let Some(id) = image {
                annot.set(KEY_IMAGE, id);
            }
        }
    }
    annot
}

fn resolve<'a>(doc: &'a Document, o: &'a Object) -> Option<&'a Object> {
    match o {
        Object::Reference(r) => doc.get_object(*r).ok(),
        other => Some(other),
    }
}

const MAX_PICTURE_PIXELS: usize = 8192 * 8192;

/// The image of a picture; files from before `KEY_IMAGE` have it in the annotation's appearance.
fn picture_image<'a>(doc: &'a Document, annot: &'a Dictionary) -> Option<&'a Stream> {
    if let Ok(image) = annot.get(KEY_IMAGE.as_bytes()) {
        return resolve(doc, image)?.as_stream().ok();
    }
    let ap = resolve(doc, annot.get(b"AP").ok()?)?.as_dict().ok()?;
    let form = resolve(doc, ap.get(b"N").ok()?)?.as_stream().ok()?;
    let resources = resolve(doc, form.dict.get(b"Resources").ok()?)?
        .as_dict()
        .ok()?;
    let xobjects = resolve(doc, resources.get(b"XObject").ok()?)?
        .as_dict()
        .ok()?;
    resolve(doc, xobjects.get(b"Im0").ok()?)?.as_stream().ok()
}

/// A picture annotation's image as PNG.
fn picture_png(doc: &Document, annot: &Dictionary) -> Option<Vec<u8>> {
    let image = picture_image(doc, annot)?;
    let width = u32::try_from(image.dict.get(b"Width").ok()?.as_i64().ok()?).ok()?;
    let height = u32::try_from(image.dict.get(b"Height").ok()?.as_i64().ok()?).ok()?;
    let pixels = width as usize * height as usize;
    if pixels > MAX_PICTURE_PIXELS {
        return None;
    }
    // Unpacked only as far as the picture needs: a few bytes can unpack to gigabytes.
    let data = |s: &Stream| -> Option<Vec<u8>> {
        use std::io::Read as _;
        match s.dict.get(b"Filter").and_then(Object::as_name) {
            Err(_) => Some(s.content.clone()),
            Ok(b"FlateDecode") => {
                let mut out = Vec::new();
                flate2::read::ZlibDecoder::new(&s.content[..])
                    .take(pixels as u64 * 3)
                    .read_to_end(&mut out)
                    .ok()?;
                Some(out)
            }
            Ok(_) => None,
        }
    };
    let rgb = data(image)?;
    let alpha = image
        .dict
        .get(b"SMask")
        .ok()
        .and_then(|m| resolve(doc, m))
        .and_then(|m| m.as_stream().ok())
        .and_then(data)
        .filter(|a| a.len() >= pixels);
    if rgb.len() < pixels * 3 {
        return None;
    }
    let mut premultiplied = Vec::with_capacity(pixels * 4);
    for i in 0..pixels {
        let a = alpha.as_ref().map_or(255, |a| a[i]);
        let scale = |c: u8| ((u16::from(c) * u16::from(a) + 127) / 255) as u8;
        premultiplied.extend([
            scale(rgb[i * 3]),
            scale(rgb[i * 3 + 1]),
            scale(rgb[i * 3 + 2]),
            a,
        ]);
    }
    let size = tiny_skia::IntSize::from_wh(width, height)?;
    tiny_skia::Pixmap::from_vec(premultiplied, size)?
        .encode_png()
        .ok()
}

/// Ductus's text boxes, formulas and pictures in a PDF written in place.
pub fn read_objects(bytes: &[u8]) -> Result<Vec<PlacedObject>, Error> {
    let doc = Document::load_mem(bytes)?;
    let mut out = Vec::new();
    for (index, (_, page)) in doc.get_pages().into_iter().enumerate() {
        let contents = page_contents(&doc, page);
        for entry in super::page_annotations(&doc, page) {
            let dict = match (&entry.0, entry.1) {
                (_, Some(d)) => d,
                (Object::Dictionary(d), None) => d,
                _ => continue,
            };
            let Some(kind) = string_value(dict, KEY_OBJECT) else {
                continue;
            };
            // Part of the page for good: shown as page content, no longer an object.
            if drawn_by(dict).is_some_and(|d| !contents.contains(d)) {
                continue;
            }
            let numbers: Vec<f64> = string_value(dict, KEY_BOX)
                .unwrap_or_default()
                .split_whitespace()
                .filter_map(|n| n.parse().ok())
                .collect();
            let [x, y, width, height] = numbers[..] else {
                continue;
            };
            let source = string_value(dict, KEY_SOURCE).unwrap_or_default();
            let scale = dict
                .get(KEY_SCALE.as_bytes())
                .ok()
                .and_then(number)
                .unwrap_or(1.0);
            let object = match kind.as_str() {
                "text" => PageObject::Text(TextBox {
                    id: StrokeId(0),
                    markdown: source,
                    x,
                    y,
                    width,
                    height,
                    scale,
                }),
                "math" => {
                    let color = super::color_of(dict);
                    PageObject::Math(MathBox {
                        id: StrokeId(0),
                        source,
                        syntax: string_value(dict, KEY_SYNTAX).unwrap_or_else(|| "latex".into()),
                        x,
                        y,
                        width,
                        height,
                        scale,
                        color,
                    })
                }
                "picture" => {
                    let Some(png) = picture_png(&doc, dict) else {
                        continue;
                    };
                    let image = Image {
                        id: StrokeId(0),
                        source,
                        x,
                        y,
                        width,
                        height,
                    };
                    PageObject::Picture(image, png)
                }
                _ => continue,
            };
            out.push(PlacedObject {
                page: index,
                object,
            });
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ductus_core::Rgba;

    fn write_all(
        pdf: &[u8],
        ink: &[super::super::PageInk],
        objects: &[PlacedObject],
        lines: &[super::super::ReadLine],
        text_layer: &[u8],
    ) -> Result<Vec<u8>, Error> {
        let additions = super::super::Additions {
            ink,
            objects,
            lines,
            text_layer,
            bookmarks: &[],
        };
        super::super::write_annotations(pdf, &additions)
    }

    #[test]
    fn plain_text_drops_markdown_marks() {
        assert_eq!(
            plain_text("# Title\n- **bold** item\n<u>under</u> 2\\*3"),
            "Title\n\u{2022} bold item\nunder 2*3"
        );
    }

    #[test]
    fn text_formulas_and_pictures_come_back_from_the_pdf() {
        let pdf = crate::testpdf::make_pdf(&[(595.0, 842.0, 0), (595.0, 842.0, 90)]);
        let mut pixmap = tiny_skia::Pixmap::new(3, 2).unwrap();
        pixmap.fill(tiny_skia::Color::from_rgba8(200, 30, 30, 255));
        let png = pixmap.encode_png().unwrap();
        let text = TextBox {
            id: StrokeId(0),
            markdown: "# Übung\n- **eins** (1)".into(),
            x: 40.0,
            y: 60.0,
            width: 300.0,
            height: 50.0,
            scale: 1.0,
        };
        let math = MathBox {
            id: StrokeId(0),
            source: r"\frac{1}{2}".into(),
            syntax: "latex".into(),
            x: 100.0,
            y: 400.0,
            width: 30.0,
            height: 40.0,
            scale: 1.5,
            color: Rgba::rgb(0.1, 0.2, 0.9),
        };
        let image = Image {
            id: StrokeId(0),
            source: "img-1.png".into(),
            x: 20.0,
            y: 30.0,
            width: 90.0,
            height: 60.0,
        };
        let placed = vec![
            PlacedObject {
                page: 0,
                object: PageObject::Text(text),
            },
            PlacedObject {
                page: 0,
                object: PageObject::Math(math),
            },
            PlacedObject {
                page: 1,
                object: PageObject::Picture(image, png.clone()),
            },
        ];
        let saved = write_all(&pdf, &[], &placed, &[], &[]).unwrap();
        assert_eq!(read_objects(&saved).unwrap(), placed);
        // Saving again replaces them; ink-only saves (export) drop them.
        let again = write_all(&saved, &[], &placed[..1], &[], &[]).unwrap();
        assert_eq!(read_objects(&again).unwrap(), placed[..1]);
        assert!(
            read_objects(&super::super::write_ink(&again, &[]).unwrap())
                .unwrap()
                .is_empty()
        );
        // Other readers get the text as plain text.
        let doc = Document::load_mem(&saved).unwrap();
        let page = *doc.get_pages().get(&1).unwrap();
        let annots = super::super::page_annotations(&doc, page);
        let free_text = annots
            .iter()
            .filter_map(|a| a.1)
            .find(|d| d.get(b"Subtype").ok() == Some(&Object::Name(b"FreeText".to_vec())))
            .unwrap();
        let Object::String(contents, _) = free_text.get(b"Contents").unwrap() else {
            panic!()
        };
        let utf16: Vec<u16> = contents[2..]
            .chunks(2)
            .map(|c| u16::from_be_bytes([c[0], c[1]]))
            .collect();
        assert_eq!(
            String::from_utf16(&utf16).unwrap(),
            "Übung\n\u{2022} eins (1)"
        );
    }

    fn text_at(page: usize, markdown: &str) -> PlacedObject {
        PlacedObject {
            page,
            object: PageObject::Text(TextBox {
                id: StrokeId(0),
                markdown: markdown.into(),
                x: 40.0,
                y: 60.0,
                width: 300.0,
                height: 50.0,
                scale: 1.0,
            }),
        }
    }

    /// What a reader that ignores annotations draws on the page, forms included.
    fn content(bytes: &[u8], page: u32) -> String {
        let doc = Document::load_mem(bytes).unwrap();
        let page = *doc.get_pages().get(&page).unwrap();
        let mut out = String::from_utf8_lossy(&doc.get_page_content(page)).into_owned();
        let resources = own_resources(&doc, page);
        for (name, form) in &dictionary_at(&doc, resources.get(b"XObject").ok()) {
            if out.contains(&format!("/{} Do", String::from_utf8_lossy(name))) {
                let form = resolve(&doc, form).unwrap().as_stream().unwrap();
                out += &String::from_utf8_lossy(&form.get_plain_content().unwrap());
            }
        }
        out.trim().to_owned()
    }

    #[test]
    fn objects_are_page_content_until_ductus_takes_them_out() {
        let pdf = crate::testpdf::make_pdf(&[(595.0, 842.0, 0)]);
        let before = content(&pdf, 1);
        let saved = write_all(&pdf, &[], &[text_at(0, "Zebra")], &[], &[]).unwrap();
        assert!(content(&saved, 1).contains("Zebra"));
        // Nothing of it shows a second time as an annotation.
        let doc = Document::load_mem(&saved).unwrap();
        let page = *doc.get_pages().get(&1).unwrap();
        for (_, dict) in super::super::page_annotations(&doc, page) {
            let dict = dict.unwrap();
            assert_eq!(dict.get(b"F").unwrap().as_i64().unwrap(), HIDDEN);
            assert!(!dict.has(b"AP"));
        }
        // Ductus draws it itself, so the page it renders is the one before.
        let shown = super::super::strip_ductus_annotations(&saved).unwrap();
        assert_eq!(content(&shown, 1), before);
        // A file another program appended to is the new base: ours must not pile up in it.
        let mut again = saved;
        for _ in 0..3 {
            let mut other = Document::load_mem(&again).unwrap();
            again.clear();
            other.save_to(&mut again).unwrap();
            again = write_all(&again, &[], &[text_at(0, "Lemur")], &[], &[]).unwrap();
        }
        let text = content(&again, 1);
        assert_eq!(text.matches("Lemur").count(), 1);
        assert!(!text.contains("Zebra"));
        assert_eq!(read_objects(&again).unwrap().len(), 1);
        let none = super::super::write_ink(&again, &[]).unwrap();
        assert_eq!(content(&none, 1), before);
    }

    #[test]
    fn text_another_program_merged_into_the_page_stays_there() {
        let pdf = crate::testpdf::make_pdf(&[(595.0, 842.0, 0)]);
        let saved = write_all(&pdf, &[], &[text_at(0, "Zebra")], &[], &[]).unwrap();
        let mut doc = Document::load_mem(&saved).unwrap();
        let page = *doc.get_pages().get(&1).unwrap();
        let merged = doc.get_page_content(page);
        let merged = doc.add_object(Stream::new(Dictionary::new(), merged));
        doc.get_dictionary_mut(page)
            .unwrap()
            .set("Contents", merged);
        let mut bytes = Vec::new();
        doc.save_to(&mut bytes).unwrap();
        // Not an object any more: Ductus would show it twice.
        assert!(read_objects(&bytes).unwrap().is_empty());
        let shown = super::super::strip_ductus_annotations(&bytes).unwrap();
        assert!(content(&shown, 1).contains("Zebra"));
    }

    #[test]
    fn the_laid_out_text_replaces_the_plain_one() {
        let pdf = crate::testpdf::make_pdf(&[(595.0, 842.0, 0), (595.0, 842.0, 90)]);
        let plain = write_all(&pdf, &[], &[text_at(1, "Zebra")], &[], &[]);
        assert!(content(&plain.unwrap(), 2).contains("Zebra"));
        let mut layer = Document::load_mem(&pdf).unwrap();
        let page = *layer.get_pages().get(&2).unwrap();
        let mark = layer.add_object(Stream::new(Dictionary::new(), b"1 2 3 4 re f".to_vec()));
        layer
            .get_dictionary_mut(page)
            .unwrap()
            .set("Contents", mark);
        let mut bytes = Vec::new();
        layer.save_to(&mut bytes).unwrap();
        let saved = write_all(&pdf, &[], &[text_at(1, "Zebra")], &[], &bytes);
        let saved = saved.unwrap();
        assert!(!content(&saved, 2).contains("Zebra"));
        let doc = Document::load_mem(&saved).unwrap();
        let drawn = doc.objects.values().any(|o| {
            o.as_stream().is_ok_and(|s| {
                s.dict
                    .get(b"Subtype")
                    .and_then(Object::as_name)
                    .is_ok_and(|n| n == b"Form")
                    && s.get_plain_content()
                        .is_ok_and(|c| c.windows(12).any(|w| w == b"1 2 3 4 re f"))
            })
        });
        assert!(drawn);
        assert_eq!(read_objects(&saved).unwrap(), [text_at(1, "Zebra")]);
    }

    #[test]
    fn long_lines_wrap_at_spaces() {
        assert_eq!(wrap("one two three four", 9), ["one two", "three", "four"]);
    }
}
