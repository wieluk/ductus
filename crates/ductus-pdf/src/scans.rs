//! Which pages of a PDF are pictures, as scanners make them.

use crate::Error;
use crate::annot::{PageGeometry, inherited};
use ductus_core::fnv1a;
use lopdf::{Dictionary, Document, Object, ObjectId};

/// Fewer pixels than this are a logo or a figure, not a page: about 60 dpi of A4.
const LEAST: i64 = 350_000;

/// The pages that are mostly picture, each with a key that stays the same as long as the page
/// looks the same, wherever it is and whatever is annotated on it.
pub fn scanned_pages(bytes: &[u8]) -> Result<Vec<(usize, u64)>, Error> {
    let doc = Document::load_mem(bytes)?;
    let mut out = Vec::new();
    for (index, page) in doc.get_pages().into_values().enumerate() {
        let mut pictures = Vec::new();
        if let Some(objects) = resources(&doc, page).and_then(|r| dictionary(&doc, r, b"XObject")) {
            collect(&doc, objects, 0, &mut pictures);
        }
        // Some scanners cut a page into strips.
        let pixels: i64 = pictures.iter().map(|p| p.0).sum();
        if pixels < LEAST {
            continue;
        }
        let g = PageGeometry::of(&doc, page);
        let shape = format!("{} {} {} {} {}", g.llx, g.lly, g.urx, g.ury, g.rotate);
        let hashes = pictures.iter().flat_map(|p| p.1.to_le_bytes());
        out.push((index, fnv1a(shape.bytes().chain(hashes))));
    }
    Ok(out)
}

/// Changes when pages are added, removed, moved or turned, but not when they are written on.
pub fn page_order(bytes: &[u8]) -> Result<u64, Error> {
    let doc = Document::load_mem(bytes)?;
    let pages = doc.get_pages().into_values().flat_map(|id| {
        let rotate = PageGeometry::of(&doc, id).rotate;
        format!("{id:?} {rotate} ").into_bytes()
    });
    Ok(fnv1a(pages))
}

fn resolved<'a>(doc: &'a Document, object: &'a Object) -> Option<&'a Object> {
    doc.dereference(object).ok().map(|(_, o)| o)
}

fn dictionary<'a>(doc: &'a Document, dict: &'a Dictionary, key: &[u8]) -> Option<&'a Dictionary> {
    resolved(doc, dict.get(key).ok()?)?.as_dict().ok()
}

fn resources(doc: &Document, page: ObjectId) -> Option<&Dictionary> {
    resolved(doc, inherited(doc, page, b"Resources")?)?
        .as_dict()
        .ok()
}

/// The pixels and content of each picture, also of those inside forms.
fn collect(doc: &Document, objects: &Dictionary, depth: u8, out: &mut Vec<(i64, u64)>) {
    for (_, object) in objects.iter() {
        let Some(Object::Stream(stream)) = resolved(doc, object) else {
            continue;
        };
        let number = |key: &[u8]| {
            let value = stream.dict.get(key).ok()?;
            resolved(doc, value)?.as_i64().ok()
        };
        match stream.dict.get(b"Subtype").and_then(Object::as_name) {
            Ok(b"Image") => {
                let pixels = number(b"Width")
                    .unwrap_or(0)
                    .saturating_mul(number(b"Height").unwrap_or(0));
                out.push((pixels, fnv1a(stream.content.iter().copied())));
            }
            Ok(b"Form") if depth < 4 => {
                if let Some(inner) = dictionary(doc, &stream.dict, b"Resources")
                    .and_then(|r| dictionary(doc, r, b"XObject"))
                {
                    collect(doc, inner, depth + 1, out);
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ductus_core::SheetEdit;

    #[test]
    fn only_pages_that_are_pictures_count() {
        let scan = include_bytes!("../../../tests/fixtures/scan.pdf");
        let found = scanned_pages(scan).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].0, 0);
        let text = crate::testpdf::make_pdf(&[(300.0, 400.0, 0)]);
        assert!(scanned_pages(&text).unwrap().is_empty());
        // Behind another page and written on, it is still the same one.
        let additions = crate::Additions {
            text_layer: &[],
            ink: &[],
            objects: &[],
            lines: &[],
            bookmarks: &[],
        };
        let written = crate::write_annotations(scan, &additions).unwrap();
        let joined = crate::merge(&[text, written]).unwrap();
        assert_eq!(scanned_pages(&joined).unwrap(), [(1, found[0].1)]);
        let order = page_order(&joined).unwrap();
        let annotated = crate::write_annotations(&joined, &additions).unwrap();
        assert_eq!(page_order(&annotated).unwrap(), order);
        let swapped = [SheetEdit::keep(1), SheetEdit::keep(0)];
        let swapped = crate::arrange_pages(&joined, &swapped).unwrap();
        assert_ne!(page_order(&swapped).unwrap(), order);
        assert_eq!(scanned_pages(&swapped).unwrap(), [(0, found[0].1)]);
    }
}
