//! Which pages of a PDF are pictures, as scanners make them.

use crate::Error;
use crate::tree::{PageGeometry, dictionary_at, page_ids, resolve, resources};
use ductus_core::fnv1a;
use lopdf::{Dictionary, Document, Object};

/// Fewer pixels than this are a logo or a figure, not a page: about 60 dpi of A4.
const LEAST: i64 = 350_000;

/// The pages that are mostly picture, each with a key that stays the same as long as the page
/// looks the same, wherever it is and whatever is annotated on it.
pub fn scanned_pages(bytes: &[u8]) -> Result<Vec<(usize, u64)>, Error> {
    let doc = Document::load_mem(bytes)?;
    let mut out = Vec::new();
    for (index, page) in page_ids(&doc).into_iter().enumerate() {
        let mut pictures = Vec::new();
        if let Some(resources) = resources(&doc, page) {
            collect(&doc, resources, 0, &mut pictures);
        }
        // Some scanners cut a page into strips.
        let pixels: i64 = pictures.iter().map(|p| p.pixels).sum();
        if pixels < LEAST {
            continue;
        }
        let PageGeometry { area, rotate } = PageGeometry::of(&doc, page);
        let shape = format!("{} {} {} {} {rotate}", area.x0, area.y0, area.x1, area.y1);
        let hashes = pictures
            .iter()
            .flat_map(|p| fnv1a(p.content.iter().copied()).to_le_bytes());
        out.push((index, fnv1a(shape.bytes().chain(hashes))));
    }
    Ok(out)
}

struct Picture<'a> {
    pixels: i64,
    content: &'a [u8],
}

/// The pictures among the resources, also those inside forms.
fn collect<'a>(
    doc: &'a Document,
    resources: &'a Dictionary,
    depth: u8,
    out: &mut Vec<Picture<'a>>,
) {
    let Some(objects) = dictionary_at(doc, resources, b"XObject") else {
        return;
    };
    for (_, object) in objects {
        let Some(Object::Stream(stream)) = resolve(doc, object) else {
            continue;
        };
        let side = |key: &[u8]| {
            let value = stream.dict.get(key).ok().and_then(|v| resolve(doc, v));
            value.and_then(|v| v.as_i64().ok()).unwrap_or(0)
        };
        match stream.dict.get(b"Subtype").and_then(Object::as_name) {
            Ok(b"Image") => out.push(Picture {
                pixels: side(b"Width").saturating_mul(side(b"Height")),
                content: &stream.content,
            }),
            Ok(b"Form") if depth < 4 => {
                if let Some(inner) = dictionary_at(doc, &stream.dict, b"Resources") {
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
        let additions = crate::Additions::default();
        let written = crate::write_annotations(scan, &additions).unwrap();
        let joined = crate::merge(&[text, written]).unwrap();
        assert_eq!(scanned_pages(&joined).unwrap(), [(1, found[0].1)]);
        let page_order = |bytes: &[u8]| crate::read_notes(bytes).unwrap().page_order;
        let order = page_order(&joined);
        let annotated = crate::write_annotations(&joined, &additions).unwrap();
        assert_eq!(page_order(&annotated), order);
        let swapped = [SheetEdit::keep(1), SheetEdit::keep(0)];
        let swapped = crate::arrange_pages(&joined, &swapped).unwrap();
        assert_ne!(page_order(&swapped), order);
        assert_eq!(scanned_pages(&swapped).unwrap(), [(0, found[0].1)]);
    }
}
