//! Moving, turning, deleting and adding pages of a PDF.

use crate::Error;
use crate::annot::{KEY_BASE, PageGeometry, inherited};
use ductus_core::SheetEdit;
use lopdf::{Dictionary, Object, ObjectId, Stream, dictionary};
use std::collections::HashSet;

/// The PDF with just the given pages, in that order. Everything beside the pages stays, such as
/// its table of contents; what was only on a deleted page is gone from the file.
pub fn arrange_pages(bytes: &[u8], edits: &[SheetEdit]) -> Result<Vec<u8>, Error> {
    let mut pdf = lopdf::Document::load_mem(bytes)?;
    let pages: Vec<ObjectId> = pdf.get_pages().into_values().collect();
    let root = pdf.catalog()?.get(b"Pages")?.as_reference()?;
    let mut kids = Vec::with_capacity(edits.len());
    let mut used = HashSet::new();
    for edit in edits {
        let &page = pages
            .get(edit.from)
            .ok_or_else(|| Error::Invalid(format!("The PDF has no page {}.", edit.from + 1)))?;
        let geometry = PageGeometry::of(&pdf, page);
        let rotate = (geometry.rotate + 90 * i64::from(edit.turns)).rem_euclid(360);
        if edit.blank {
            let contents = pdf.add_object(Stream::new(Dictionary::new(), Vec::new()));
            let blank = pdf.add_object(dictionary! {
                "Type" => "Page",
                "Parent" => root,
                "MediaBox" => vec![
                    geometry.llx.into(),
                    geometry.lly.into(),
                    geometry.urx.into(),
                    geometry.ury.into(),
                ],
                "Rotate" => rotate,
                "Resources" => Dictionary::new(),
                "Contents" => contents,
            });
            kids.push(Object::Reference(blank));
            continue;
        }
        if !used.insert(page) {
            return Err(Error::Invalid("A page can't be in a PDF twice.".into()));
        }
        // The page tree becomes flat, so pages take along what they inherited from it.
        let own: Vec<(&[u8], Object)> = [&b"MediaBox"[..], b"CropBox", b"Resources"]
            .into_iter()
            .filter_map(|key| inherited(&pdf, page, key).map(|v| (key, v.clone())))
            .collect();
        let dict = pdf.get_dictionary_mut(page)?;
        for (key, value) in own {
            if !dict.has(key) {
                dict.set(key, value);
            }
        }
        dict.set("Rotate", rotate);
        dict.set("Parent", root);
        kids.push(Object::Reference(page));
    }
    if used.is_empty() {
        return Err(Error::Invalid("A PDF keeps at least one page.".into()));
    }
    // Links to a deleted page lead nowhere, which readers ignore.
    for page in pages.iter().filter(|p| !used.contains(p)) {
        pdf.objects.remove(page);
    }
    let count = kids.len() as i64;
    pdf.objects.insert(
        root,
        Object::Dictionary(dictionary! { "Type" => "Pages", "Kids" => kids, "Count" => count }),
    );
    // Written whole: nothing of the file as it was is left to go back to.
    pdf.trailer.remove(KEY_BASE.as_bytes());
    pdf.prune_objects();
    let mut out = Vec::with_capacity(bytes.len());
    pdf.save_to(&mut out)?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testpdf::make_pdf;
    use ductus_core::with_blank_after;

    fn geometries(pdf: &[u8]) -> Vec<((f64, f64), i64)> {
        let doc = lopdf::Document::load_mem(pdf).unwrap();
        doc.get_pages()
            .into_values()
            .map(|p| {
                let g = PageGeometry::of(&doc, p);
                (g.size(), g.rotate)
            })
            .collect()
    }

    #[test]
    fn a_blank_page_has_the_size_of_the_one_before() {
        let pdf = make_pdf(&[(595.0, 842.0, 0), (842.0, 595.0, 90)]);
        let out = arrange_pages(&pdf, &with_blank_after(2, 0)).unwrap();
        assert_eq!(
            geometries(&out),
            [
                ((595.0, 842.0), 0),
                ((595.0, 842.0), 0),
                ((842.0, 595.0), 90)
            ]
        );
        let out = arrange_pages(&pdf, &with_blank_after(2, 1)).unwrap();
        assert_eq!(geometries(&out)[2], ((842.0, 595.0), 90));
    }

    #[test]
    fn pages_move_turn_and_go() {
        let pdf = make_pdf(&[(595.0, 842.0, 0), (300.0, 200.0, 270), (400.0, 400.0, 0)]);
        let edits = [
            SheetEdit::keep(2),
            SheetEdit {
                turns: 1,
                ..SheetEdit::keep(1)
            },
        ];
        let out = arrange_pages(&pdf, &edits).unwrap();
        assert_eq!(geometries(&out), [((400.0, 400.0), 0), ((300.0, 200.0), 0)]);
        // Nothing of the deleted page is left in the file.
        assert!(out.len() < pdf.len());
        let doc = lopdf::Document::load_mem(&out).unwrap();
        let streams = doc.objects.values().filter_map(|o| o.as_stream().ok());
        let contents = streams.filter(|s| !s.dict.has_type(b"XRef"));
        assert_eq!(contents.count(), 2);
    }

    #[test]
    fn a_pdf_keeps_a_page_and_no_page_twice() {
        let pdf = make_pdf(&[(595.0, 842.0, 0)]);
        assert!(arrange_pages(&pdf, &[]).is_err());
        assert!(arrange_pages(&pdf, &[SheetEdit::keep(0), SheetEdit::keep(0)]).is_err());
        assert!(arrange_pages(&pdf, &[SheetEdit::keep(1)]).is_err());
    }

    #[test]
    fn what_a_page_inherited_stays_with_it() {
        let mut doc = lopdf::Document::load_mem(&make_pdf(&[(300.0, 200.0, 0)])).unwrap();
        let page = doc.get_pages()[&1];
        let parent = doc
            .get_dictionary(page)
            .unwrap()
            .get(b"Parent")
            .unwrap()
            .as_reference()
            .unwrap();
        let media = doc
            .get_dictionary_mut(page)
            .unwrap()
            .remove(b"MediaBox")
            .unwrap();
        let tree = doc.get_dictionary_mut(parent).unwrap();
        tree.set("MediaBox", media);
        tree.set("Rotate", 90);
        let mut pdf = Vec::new();
        doc.save_to(&mut pdf).unwrap();
        let out = arrange_pages(&pdf, &with_blank_after(1, 0)).unwrap();
        assert_eq!(geometries(&out), [((300.0, 200.0), 90); 2]);
    }
}
