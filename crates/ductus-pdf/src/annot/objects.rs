//! Text boxes, formulas and pictures on a PDF written in place. They are drawn into the page
//! itself, as many readers skip annotations. A hidden annotation per object keeps what Ductus
//! needs to edit it again and names the content stream that draws it.

use super::lines::parse_box;
use super::{color_object, color_of, page_annotations};
use crate::PdfImage;
use crate::content::{draw, fill, numbers, picture_at};
use crate::layers::text_runs;
use crate::overlay::PageForm;
use crate::tree::{PageGeometry, PageParts, number_at, rect_object, resolve, text_at};
use ductus_core::{Image, Item, ItemRef, MathBox, Moment, Png, StrokeId, TextBox, UNITS_PER_POINT};
use ductus_ink::{item_box, item_rect};
use kurbo::{Affine, Rect, Size};
use lopdf::{Dictionary, Document, Object, ObjectId, Stream, dictionary};
use std::collections::HashMap;
use tiny_skia::{ColorU8, IntSize, Pixmap};

const KEY_OBJECT: &[u8] = b"DuctusObject";
const KEY_SOURCE: &[u8] = b"DuctusSource";
const KEY_SYNTAX: &[u8] = b"DuctusSyntax";
const KEY_SCALE: &[u8] = b"DuctusScale";
/// Where it sits on its page before its turn, in document units: "x y width height".
const KEY_BOX: &[u8] = b"DuctusBox";
/// Clockwise degrees it is turned about its centre, if it is.
const KEY_ANGLE: &[u8] = b"DuctusAngle";
/// On an annotation: the content stream of the page that draws the object.
pub(super) const KEY_DRAWN: &[u8] = b"DuctusDrawn";
/// On an annotation: a picture's image.
const KEY_IMAGE: &[u8] = b"DuctusImage";
/// Marks the stream before the page's own content, which only saves the graphics state.
const KEY_WRAP: &[u8] = b"DuctusWrap";
const XOBJECT_PREFIX: &str = "DxObject";
/// Hidden and not viewed: the page content shows the object already.
const HIDDEN: i64 = 2 | 32;
const MAX_PICTURE_PIXELS: usize = 8192 * 8192;

/// A text box, formula or picture on a page of the PDF, in that page's document units.
#[derive(Debug, Clone, PartialEq)]
pub struct PlacedObject {
    pub page: usize,
    /// Its place in the stack, among ink and objects alike.
    pub order: usize,
    pub item: Item,
    /// Of a picture.
    pub png: Png,
    pub at: Option<Moment>,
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

fn form(doc: &mut Document, bbox: Rect, resources: Dictionary, content: Vec<u8>) -> ObjectId {
    let dict = dictionary! {
        "Type" => "XObject",
        "Subtype" => "Form",
        "BBox" => rect_object(bbox),
        "Resources" => resources,
    };
    doc.add_object(Stream::new(dict, content))
}

fn text_appearance(doc: &mut Document, area: Size, t: &TextBox) -> ObjectId {
    let size = TextBox::FONT_SIZE * t.scale / UNITS_PER_POINT;
    let leading = size * 1.3;
    // Helvetica averages about half an em per character.
    let lines = wrap(
        &plain_text(&t.markdown),
        (area.width / (size * 0.5)) as usize,
    );
    let mut content = format!(
        "BT /F1 {} Tf 0.102 0.102 0.122 rg {} TL {} Td\n",
        numbers(&[size]),
        numbers(&[leading]),
        numbers(&[0.0, area.height - size]),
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
    form(doc, area.to_rect(), resources, content)
}

fn math_appearance(doc: &mut Document, to_user: Affine, rect: Rect, m: &MathBox) -> ObjectId {
    let mut content = String::new();
    for (path, color) in ductus_math::outlines(m) {
        fill(&mut content, &(to_user * path), color);
    }
    form(doc, rect, Dictionary::new(), content.into_bytes())
}

/// What the page draws without our objects, if it draws any. A stream another program merged
/// into the page is gone: then the object is part of the page for good.
pub(super) fn undrawn(doc: &Document, page: ObjectId) -> Option<PageParts> {
    let annotations = page_annotations(doc, page);
    let drawn = annotations.iter().filter_map(|a| a.1?.get(KEY_DRAWN).ok());
    let drawn: Vec<&Object> = drawn.collect();
    let mut parts = PageParts::of(doc, page);
    if !parts.contents.iter().any(|c| drawn.contains(&c)) {
        return None;
    }
    let wraps = |o: &Object| {
        resolve(doc, o)
            .and_then(|o| o.as_stream().ok())
            .is_some_and(|s| s.dict.has(KEY_WRAP))
    };
    parts.contents.retain(|c| !drawn.contains(&c) && !wraps(c));
    parts.xobjects = std::mem::take(&mut parts.xobjects)
        .into_iter()
        .filter(|(name, _)| !name.starts_with(XOBJECT_PREFIX.as_bytes()))
        .collect();
    Some(parts)
}

pub(super) fn text_forms_needed(objects: &[&PlacedObject]) -> usize {
    let items: Vec<ItemRef> = objects.iter().map(|o| o.item.as_ref()).collect();
    text_runs(&items).len()
}

/// Draws the objects on the page, bottom first, and returns their annotations. The next pages of
/// `text` have the text boxes, if they could be laid out.
pub(super) fn add_objects(
    doc: &mut Document,
    page: ObjectId,
    parts: &mut PageParts,
    geometry: &PageGeometry,
    objects: &[&PlacedObject],
    text: &mut impl Iterator<Item = PageForm>,
) -> Vec<Object> {
    let to_user = geometry.to_user();
    let items: Vec<ItemRef> = objects.iter().map(|o| o.item.as_ref()).collect();
    let runs = text_runs(&items).into_iter();
    let forms: HashMap<usize, Option<PageForm>> = runs.map(|(at, _)| (at, text.next())).collect();
    let laid_out = forms.values().all(Option::is_some);
    let mut content = String::new();
    let mut place = |id: ObjectId, at: Affine| {
        draw(&mut content, &parts.add(XOBJECT_PREFIX, id), at);
    };
    let mut annots = Vec::new();
    for (index, object) in objects.iter().enumerate() {
        let item = object.item.as_ref();
        let (local, turn) = item_box(item);
        if local.width() <= 0.0 || local.height() <= 0.0 {
            continue;
        }
        let rect = to_user.transform_rect_bbox(item_rect(item));
        let mut annot = annotation(page, rect, local, &object.item);
        super::set_moment(&mut annot, object.at);
        annot.set(super::KEY_ORDER, object.order as i64);
        match &object.item {
            Item::Text(_) if laid_out => {
                if let Some(Some(form)) = forms.get(&index) {
                    place(form.id, form.at(geometry));
                }
            }
            Item::Text(t) => {
                // Its lower left corner, y up, in points.
                let (u, corner) = (UNITS_PER_POINT, (local.x0, local.y1));
                let frame = Affine::new([u, 0.0, 0.0, -u, corner.0, corner.1]);
                let size = Size::new(local.width() / u, local.height() / u);
                place(text_appearance(doc, size, t), to_user * turn * frame);
            }
            Item::Math(m) => place(math_appearance(doc, to_user, rect, m), Affine::IDENTITY),
            Item::Image(i) => {
                let Some(pixels) = PdfImage::from_png(&object.png) else {
                    continue;
                };
                let id = pixels.add_to(doc);
                place(id, to_user * picture_at(i));
                annot.set(KEY_IMAGE, id);
            }
            Item::Stroke(_) => {}
        }
        annots.push(annot);
    }
    let ours = parts.draw(doc, dictionary! { KEY_WRAP => true }, &content);
    let annots = annots.into_iter().map(|mut annot| {
        annot.set(KEY_DRAWN, ours);
        doc.add_object(annot).into()
    });
    annots.collect()
}

/// The hidden annotation that keeps the object editable.
fn annotation(page: ObjectId, rect: Rect, local: Rect, item: &Item) -> Dictionary {
    let area = [local.x0, local.y0, local.width(), local.height()];
    let mut annot = dictionary! {
        "Type" => "Annot",
        "Rect" => rect_object(rect),
        "F" => HIDDEN,
        "P" => page,
        "T" => Object::string_literal("Ductus"),
        KEY_BOX => Object::string_literal(numbers(&area)),
    };
    let details = match item {
        Item::Text(t) => {
            let size = TextBox::FONT_SIZE * t.scale / UNITS_PER_POINT;
            dictionary! {
                "Subtype" => "FreeText",
                "Contents" => lopdf::text_string(&plain_text(&t.markdown)),
                "DA" => Object::string_literal(format!("/Helv {} Tf 0 g", numbers(&[size]))),
                KEY_OBJECT => "text",
                KEY_SOURCE => Object::string_literal(t.markdown.as_str()),
                KEY_SCALE => t.scale,
            }
        }
        Item::Math(m) => dictionary! {
            "Subtype" => "Stamp",
            "Name" => "Formula",
            "Contents" => lopdf::text_string(&m.source),
            "C" => color_object(m.color),
            KEY_OBJECT => "math",
            KEY_SOURCE => Object::string_literal(m.source.as_str()),
            KEY_SYNTAX => m.syntax.as_str(),
            KEY_SCALE => m.scale,
        },
        Item::Image(i) => dictionary! {
            "Subtype" => "Stamp",
            "Name" => "Picture",
            KEY_OBJECT => "picture",
            KEY_SOURCE => Object::string_literal(i.source.as_str()),
        },
        // Ink has its own annotations.
        Item::Stroke(_) => Dictionary::new(),
    };
    annot.extend(&details);
    if let Some((_, angle)) = item.as_ref().placement()
        && angle != 0.0
    {
        annot.set(KEY_ANGLE, angle);
    }
    annot
}

/// Nothing beyond `most` bytes: a few bytes can unpack to gigabytes.
fn unpacked(stream: &Stream, most: usize) -> Option<Vec<u8>> {
    if stream.dict.has(b"Filter") {
        stream.decompressed_content_with_limit(most).ok()
    } else {
        Some(stream.content.clone())
    }
}

/// A picture annotation's image as PNG.
fn picture_png(doc: &Document, annot: &Dictionary) -> Option<Png> {
    let image = resolve(doc, annot.get(KEY_IMAGE).ok()?)?.as_stream().ok()?;
    let side = |key| u32::try_from(image.dict.get(key).ok()?.as_i64().ok()?).ok();
    let size = IntSize::from_wh(side(b"Width")?, side(b"Height")?)?;
    let pixels = size.width() as usize * size.height() as usize;
    if pixels > MAX_PICTURE_PIXELS {
        return None;
    }
    let rgb = unpacked(image, pixels * 3).filter(|d| d.len() >= pixels * 3)?;
    let alpha = image
        .dict
        .get(b"SMask")
        .ok()
        .and_then(|m| unpacked(resolve(doc, m)?.as_stream().ok()?, pixels))
        .filter(|a| a.len() >= pixels);
    let mut data = Vec::with_capacity(pixels * 4);
    for (i, &[r, g, b]) in rgb.as_chunks().0.iter().take(pixels).enumerate() {
        let a = alpha.as_ref().map_or(255, |a| a[i]);
        let c = ColorU8::from_rgba(r, g, b, a).premultiply();
        data.extend([c.red(), c.green(), c.blue(), c.alpha()]);
    }
    Pixmap::from_vec(data, size)?
        .encode_png()
        .ok()
        .map(Into::into)
}

fn read_object(doc: &Document, dict: &Dictionary) -> Option<(Item, Png)> {
    let id = StrokeId(0);
    let [x, y, width, height] = parse_box(&text_at(dict, KEY_BOX)?)?;
    let source = text_at(dict, KEY_SOURCE).unwrap_or_default();
    let scale = number_at(dict, KEY_SCALE).unwrap_or(1.0);
    let angle = number_at(dict, KEY_ANGLE).unwrap_or(0.0);
    let mut png = Png::default();
    let item = match text_at(dict, KEY_OBJECT)?.as_str() {
        "text" => Item::Text(TextBox {
            id,
            markdown: source,
            x,
            y,
            width,
            height,
            angle,
            scale,
        }),
        "math" => Item::Math(MathBox {
            id,
            source,
            syntax: text_at(dict, KEY_SYNTAX).unwrap_or_else(|| "latex".into()),
            x,
            y,
            width,
            height,
            angle,
            scale,
            color: color_of(dict),
        }),
        "picture" => {
            png = picture_png(doc, dict)?;
            Item::Image(Image {
                id,
                source,
                x,
                y,
                width,
                height,
                angle,
            })
        }
        _ => return None,
    };
    Some((item, png))
}

/// The text boxes, formulas and pictures Ductus wrote on a page.
pub(super) fn read(doc: &Document, page: ObjectId, index: usize) -> Vec<PlacedObject> {
    let contents = PageParts::of(doc, page).contents;
    // One whose stream is gone became page content, and is no longer an object.
    let editable = |d: &&Dictionary| d.get(KEY_DRAWN).is_ok_and(|s| contents.contains(s));
    page_annotations(doc, page)
        .iter()
        .filter_map(|a| a.1)
        .filter(editable)
        .filter_map(|dict| {
            let (item, png) = read_object(doc, dict)?;
            Some(PlacedObject {
                page: index,
                order: super::order(dict),
                item,
                png,
                at: super::moment(dict),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tree::{dictionary_at, page_ids, resources};
    use crate::{Additions, read_saved, write_annotations};
    use ductus_core::Rgba;

    fn write_all(pdf: &[u8], objects: &[PlacedObject], text_layer: &[u8]) -> Vec<u8> {
        let additions = Additions {
            objects,
            text_layer,
            ..Additions::default()
        };
        write_annotations(pdf, &additions).unwrap()
    }

    fn read(pdf: &[u8]) -> Vec<PlacedObject> {
        read_saved(pdf.to_vec()).unwrap().0.objects
    }

    /// The PDF as pdfium shows it, without our objects.
    fn shown(pdf: &[u8]) -> Vec<u8> {
        read_saved(pdf.to_vec()).unwrap().1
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
        let png = Png::from(pixmap.encode_png().unwrap());
        let text = TextBox {
            id: StrokeId(0),
            markdown: "# Übung\n- **eins** (1)".into(),
            x: 40.0,
            y: 60.0,
            width: 300.0,
            height: 50.0,
            angle: 0.0,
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
            angle: 0.0,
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
            angle: 0.0,
        };
        let placed = vec![
            placed_at(0, Item::Text(text)),
            placed_at(0, Item::Math(math)),
            PlacedObject {
                png: png.clone(),
                at: "20261229094500,83200".parse().ok(),
                ..placed_at(1, Item::Image(image))
            },
        ];
        let saved = write_all(&pdf, &placed, &[]);
        assert_eq!(read(&saved), placed);
        // Saving again replaces them; ink-only saves (export) drop them.
        let again = write_all(&saved, &placed[..1], &[]);
        assert_eq!(read(&again), placed[..1]);
        assert!(read(&write_all(&again, &[], &[])).is_empty());
        // Other readers get the text as plain text.
        let doc = Document::load_mem(&saved).unwrap();
        let page = page_ids(&doc)[0];
        let annots = page_annotations(&doc, page);
        let free_text = annots
            .iter()
            .filter_map(|a| a.1)
            .find(|d| d.get(b"Subtype").ok() == Some(&Object::Name(b"FreeText".to_vec())))
            .unwrap();
        let contents = free_text.get(b"Contents").unwrap();
        let contents = lopdf::decode_text_string(contents).unwrap();
        assert_eq!(contents, "Übung\n\u{2022} eins (1)");
    }

    fn placed_at(page: usize, item: Item) -> PlacedObject {
        PlacedObject {
            page,
            order: 0,
            item,
            png: Png::default(),
            at: None,
        }
    }

    fn text_at(page: usize, markdown: &str) -> PlacedObject {
        let text = TextBox {
            id: StrokeId(0),
            markdown: markdown.into(),
            x: 40.0,
            y: 60.0,
            width: 300.0,
            height: 50.0,
            angle: 0.0,
            scale: 1.0,
        };
        placed_at(page, Item::Text(text))
    }

    /// What a reader that ignores annotations draws on the page, forms included.
    fn content(bytes: &[u8], page: usize) -> String {
        let doc = Document::load_mem(bytes).unwrap();
        let page = page_ids(&doc)[page - 1];
        let mut out = String::from_utf8_lossy(&doc.get_page_content(page)).into_owned();
        let resources = resources(&doc, page).unwrap();
        for (name, form) in dictionary_at(&doc, resources, b"XObject")
            .into_iter()
            .flatten()
        {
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
        let saved = write_all(&pdf, &[text_at(0, "Zebra")], &[]);
        assert!(content(&saved, 1).contains("Zebra"));
        // Nothing of it shows a second time as an annotation.
        let doc = Document::load_mem(&saved).unwrap();
        let page = page_ids(&doc)[0];
        for (_, dict) in page_annotations(&doc, page) {
            let dict = dict.unwrap();
            assert_eq!(dict.get(b"F").unwrap().as_i64().unwrap(), HIDDEN);
            assert!(!dict.has(b"AP"));
        }
        // Ductus draws it itself, so the page it renders is the one before.
        let shown = shown(&saved);
        assert_eq!(content(&shown, 1), before);
        // A file another program appended to is the new base: ours must not pile up in it.
        let mut again = saved;
        for _ in 0..3 {
            let mut other = Document::load_mem(&again).unwrap();
            again.clear();
            other.save_to(&mut again).unwrap();
            again = write_all(&again, &[text_at(0, "Lemur")], &[]);
        }
        let text = content(&again, 1);
        assert_eq!(text.matches("Lemur").count(), 1);
        assert!(!text.contains("Zebra"));
        assert_eq!(read(&again).len(), 1);
        let none = write_all(&again, &[], &[]);
        assert_eq!(content(&none, 1), before);
    }

    #[test]
    fn text_another_program_merged_into_the_page_stays_there() {
        let pdf = crate::testpdf::make_pdf(&[(595.0, 842.0, 0)]);
        let saved = write_all(&pdf, &[text_at(0, "Zebra")], &[]);
        let mut doc = Document::load_mem(&saved).unwrap();
        let page = page_ids(&doc)[0];
        let merged = doc.get_page_content(page);
        let merged = doc.add_object(Stream::new(Dictionary::new(), merged));
        doc.get_dictionary_mut(page)
            .unwrap()
            .set("Contents", merged);
        let mut bytes = Vec::new();
        doc.save_to(&mut bytes).unwrap();
        // Not an object any more: Ductus would show it twice.
        assert!(read(&bytes).is_empty());
        let shown = shown(&bytes);
        assert!(content(&shown, 1).contains("Zebra"));
    }

    #[test]
    fn an_object_ductus_cannot_read_stays_in_the_pdf() {
        let pdf = crate::testpdf::make_pdf(&[(595.0, 842.0, 0)]);
        let mut doc = Document::load_mem(&pdf).unwrap();
        let page = page_ids(&doc)[0];
        let foreign = dictionary! { "Type" => "Annot", KEY_OBJECT => "picture" };
        let foreign = doc.add_object(foreign);
        doc.get_dictionary_mut(page)
            .unwrap()
            .set("Annots", vec![foreign.into()]);
        let mut bytes = Vec::new();
        doc.save_to(&mut bytes).unwrap();
        assert!(read(&bytes).is_empty());
        let saved = write_all(&bytes, &[text_at(0, "Zebra")], &[]);
        assert_eq!(read(&saved), [text_at(0, "Zebra")]);
        for pdf in [&saved, &shown(&saved)] {
            let doc = Document::load_mem(pdf).unwrap();
            let annots = page_annotations(&doc, page_ids(&doc)[0]);
            assert!(annots.iter().any(|a| !a.1.unwrap().has(KEY_DRAWN)));
        }
    }

    #[test]
    fn the_laid_out_text_replaces_the_plain_one() {
        let pdf = crate::testpdf::make_pdf(&[(595.0, 842.0, 0), (595.0, 842.0, 90)]);
        let plain = write_all(&pdf, &[text_at(1, "Zebra")], &[]);
        assert!(content(&plain, 2).contains("Zebra"));
        // Only pages with text are laid out.
        let layer = crate::testpdf::make_pdf(&[(842.0, 595.0, 0)]);
        let mut layer = Document::load_mem(&layer).unwrap();
        let page = page_ids(&layer)[0];
        let mark = layer.add_object(Stream::new(Dictionary::new(), b"1 2 3 4 re f".to_vec()));
        layer
            .get_dictionary_mut(page)
            .unwrap()
            .set("Contents", mark);
        let mut bytes = Vec::new();
        layer.save_to(&mut bytes).unwrap();
        let saved = write_all(&pdf, &[text_at(1, "Zebra")], &bytes);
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
        assert_eq!(read(&saved), [text_at(1, "Zebra")]);
    }

    #[test]
    fn long_lines_wrap_at_spaces() {
        assert_eq!(wrap("one two three four", 9), ["one two", "three", "four"]);
    }
}
