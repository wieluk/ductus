//! Several PDFs as one, such as the pages of a notebook exported together.

use crate::Error;
use crate::tree::{blank_page, keep_inherited, page_ids, with_pages};
use kurbo::Rect;
use lopdf::{Document, ObjectId};
use std::collections::HashSet;

/// Where a page of a composed PDF comes from; blank sizes are in PDF points.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SheetSource {
    Page { file: usize, index: usize },
    Blank { width: f64, height: f64 },
}

/// The pages of `files`, one after another.
pub fn merge(files: &[Vec<u8>]) -> Result<Vec<u8>, Error> {
    let (doc, pages) = join(files)?;
    let pages = pages.concat();
    if pages.is_empty() {
        return Err(no_pages());
    }
    with_pages(doc, &pages)
}

/// Pages picked from `files` and blank pages, in the given order; a page may be picked twice.
pub fn compose(files: &[Vec<u8>], sheets: &[SheetSource]) -> Result<Vec<u8>, Error> {
    let (mut doc, pages) = join(files)?;
    let mut used = HashSet::new();
    let mut picked = Vec::with_capacity(sheets.len());
    for sheet in sheets {
        picked.push(match *sheet {
            SheetSource::Page { file, index } => {
                let page = *pages
                    .get(file)
                    .and_then(|pages| pages.get(index))
                    .ok_or_else(|| Error::Invalid(format!("The PDF has no page {}.", index + 1)))?;
                if used.insert(page) {
                    page
                } else {
                    // A page object can only appear once in the tree.
                    let mut copy = doc.get_dictionary(page)?.clone();
                    copy.remove(b"Annots");
                    doc.add_object(copy)
                }
            }
            SheetSource::Blank { width, height } => {
                let blank = blank_page(&mut doc, Rect::new(0.0, 0.0, width, height));
                doc.add_object(blank)
            }
        });
    }
    if picked.is_empty() {
        return Err(no_pages());
    }
    with_pages(doc, &picked)
}

fn no_pages() -> Error {
    Error::Invalid("There are no pages to export.".into())
}

/// Everything of `files` in one document, and the pages of each.
fn join(files: &[Vec<u8>]) -> Result<(Document, Vec<Vec<ObjectId>>), Error> {
    let mut out = Document::with_version("1.7");
    let mut file_pages = Vec::with_capacity(files.len());
    for bytes in files {
        let mut doc = Document::load_mem(bytes)?;
        doc.renumber_objects_with(out.max_id + 1);
        out.max_id = out.max_id.max(doc.max_id);
        let pages = page_ids(&doc);
        for &page in &pages {
            keep_inherited(&mut doc, page)?;
        }
        file_pages.push(pages);
        out.objects.extend(doc.objects);
    }
    Ok((out, file_pages))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testpdf::make_pdf;
    use crate::tree::PageGeometry;

    #[test]
    fn merged_pages_keep_their_order_and_size() {
        let a = make_pdf(&[(595.0, 842.0, 0)]);
        let b = make_pdf(&[(842.0, 595.0, 90), (300.0, 300.0, 0)]);
        let merged = merge(&[a, b]).unwrap();
        let doc = lopdf::Document::load_mem(&merged).unwrap();
        let pages = page_ids(&doc);
        assert_eq!(pages.len(), 3);
        let size = |i: usize| <(f64, f64)>::from(PageGeometry::of(&doc, pages[i]).area.size());
        assert_eq!(size(0), (595.0, 842.0));
        assert_eq!(size(1), (842.0, 595.0));
        assert_eq!(PageGeometry::of(&doc, pages[1]).rotate, 90);
        assert_eq!(size(2), (300.0, 300.0));
        assert!(merge(&[]).is_err());
    }

    #[test]
    fn composed_pages_follow_the_sheets() {
        let a = make_pdf(&[(595.0, 842.0, 0), (300.0, 300.0, 0)]);
        let sheets = [
            SheetSource::Page { file: 0, index: 1 },
            SheetSource::Blank {
                width: 200.0,
                height: 100.0,
            },
            SheetSource::Page { file: 0, index: 1 },
        ];
        let composed = compose(std::slice::from_ref(&a), &sheets).unwrap();
        let doc = lopdf::Document::load_mem(&composed).unwrap();
        let pages = page_ids(&doc);
        let size = |i: usize| <(f64, f64)>::from(PageGeometry::of(&doc, pages[i]).area.size());
        assert_eq!(
            (size(0), size(1), size(2)),
            ((300.0, 300.0), (200.0, 100.0), (300.0, 300.0))
        );
        assert!(compose(&[a], &[SheetSource::Page { file: 0, index: 2 }]).is_err());
    }
}
