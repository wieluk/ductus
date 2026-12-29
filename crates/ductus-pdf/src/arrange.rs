//! Moving, turning, deleting and adding pages of a PDF.

use crate::Error;
use crate::annot::KEY_BASE;
use crate::tree::{PageGeometry, blank_page, keep_inherited, page_ids, saved, set_pages};
use ductus_core::SheetEdit;
use std::collections::HashSet;

/// The PDF with just the given pages, in that order. Everything beside the pages stays, such as
/// its table of contents; what was only on a deleted page is gone from the file.
pub fn arrange_pages(bytes: &[u8], edits: &[SheetEdit]) -> Result<Vec<u8>, Error> {
    let mut pdf = lopdf::Document::load_mem(bytes)?;
    let old = page_ids(&pdf);
    let root = pdf.catalog()?.get(b"Pages")?.as_reference()?;
    let mut new = Vec::with_capacity(edits.len());
    let mut used = HashSet::new();
    for edit in edits {
        let &page = old
            .get(edit.from)
            .ok_or_else(|| Error::Invalid(format!("The PDF has no page {}.", edit.from + 1)))?;
        let geometry = PageGeometry::of(&pdf, page);
        let page = if edit.blank {
            let blank = blank_page(&mut pdf, geometry.area);
            pdf.add_object(blank)
        } else if used.insert(page) {
            keep_inherited(&mut pdf, page)?;
            page
        } else {
            return Err(Error::Invalid("A page can't be in a PDF twice.".into()));
        };
        let rotate = (geometry.rotate + 90 * i64::from(edit.turns)).rem_euclid(360);
        pdf.get_dictionary_mut(page)?.set("Rotate", rotate);
        new.push(page);
    }
    if used.is_empty() {
        return Err(Error::Invalid("A PDF keeps at least one page.".into()));
    }
    // Links to a deleted page lead nowhere, which readers ignore.
    for page in old.iter().filter(|p| !used.contains(p)) {
        pdf.objects.remove(page);
    }
    set_pages(&mut pdf, root, &new)?;
    // Written whole: nothing of the file as it was is left to go back to.
    pdf.trailer.remove(KEY_BASE);
    pdf.prune_objects();
    saved(&mut pdf)
}

/// The PDF with the pages of another one after its own. Everything else of it stays.
pub fn append_pages(bytes: &[u8], other: &[u8]) -> Result<Vec<u8>, Error> {
    let mut pdf = lopdf::Document::load_mem(bytes)?;
    let mut other = lopdf::Document::load_mem(other)?;
    let mut pages = page_ids(&pdf);
    for &page in &pages {
        keep_inherited(&mut pdf, page)?;
    }
    other.renumber_objects_with(pdf.max_id + 1);
    let added = page_ids(&other);
    for &page in &added {
        keep_inherited(&mut other, page)?;
    }
    pdf.max_id = pdf.max_id.max(other.max_id);
    pdf.objects.extend(other.objects);
    pages.extend(added);
    let root = pdf.catalog()?.get(b"Pages")?.as_reference()?;
    set_pages(&mut pdf, root, &pages)?;
    pdf.trailer.remove(KEY_BASE);
    pdf.prune_objects();
    saved(&mut pdf)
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
                (g.area.size().into(), g.rotate)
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
    fn pages_of_another_pdf_go_between() {
        let pdf = make_pdf(&[(595.0, 842.0, 0), (400.0, 400.0, 0)]);
        let all = append_pages(&pdf, &make_pdf(&[(300.0, 200.0, 90)])).unwrap();
        let out = arrange_pages(&all, &[0, 2, 1].map(SheetEdit::keep)).unwrap();
        assert_eq!(
            geometries(&out),
            [
                ((595.0, 842.0), 0),
                ((300.0, 200.0), 90),
                ((400.0, 400.0), 0)
            ]
        );
        assert!(append_pages(&pdf, b"no PDF").is_err());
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
