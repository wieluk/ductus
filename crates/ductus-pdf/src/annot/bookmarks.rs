//! Our bookmarks in a PDF's own table of contents, after its entries, so every reader lists them.

use super::{PageGeometry, number};
use crate::Error;
use kurbo::Point;
use lopdf::{Dictionary, Document, IncrementalDocument, Object, ObjectId, dictionary};
use std::collections::HashSet;

/// On our entries: how far down the page, in document units.
const KEY_BOOKMARK: &str = "DuctusBookmark";
/// More entries than this at the top are not looked at; broken ones can go round in circles.
const MOST: usize = 5000;

#[derive(Debug, Clone, PartialEq)]
pub struct PageBookmark {
    pub page: usize,
    /// Below the top of its page, in document units.
    pub y: f64,
    /// Without one it is listed by its page number.
    pub title: String,
}

fn link(dict: &Dictionary, key: &str) -> Option<ObjectId> {
    dict.get(key.as_bytes()).ok()?.as_reference().ok()
}

/// The entries at the top, in order.
fn entries(doc: &Document, root: ObjectId) -> Vec<ObjectId> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut next = doc.get_dictionary(root).ok().and_then(|r| link(r, "First"));
    while let Some(id) = next
        && out.len() < MOST
        && seen.insert(id)
        && let Ok(dict) = doc.get_dictionary(id)
    {
        out.push(id);
        next = link(dict, "Next");
    }
    out
}

fn is_ours(doc: &Document, id: ObjectId) -> bool {
    doc.get_dictionary(id)
        .is_ok_and(|d| d.has(KEY_BOOKMARK.as_bytes()))
}

fn outline(doc: &Document) -> Option<ObjectId> {
    let root = link(doc.catalog().ok()?, "Outlines")?;
    doc.get_dictionary(root).ok()?;
    Some(root)
}

/// Makes `ids` the entries at the top; `counted` more of them are shown than before.
fn relink(doc: &mut Document, root: ObjectId, ids: &[ObjectId], counted: i64) -> Result<(), Error> {
    let set = |dict: &mut Dictionary, key: &str, to: Option<&ObjectId>| match to {
        Some(&id) => dict.set(key, Object::Reference(id)),
        None => {
            dict.remove(key.as_bytes());
        }
    };
    for (i, &id) in ids.iter().enumerate() {
        let entry = doc.get_dictionary_mut(id)?;
        set(entry, "Prev", i.checked_sub(1).map(|i| &ids[i]));
        set(entry, "Next", ids.get(i + 1));
    }
    let top = doc.get_dictionary_mut(root)?;
    set(top, "First", ids.first());
    set(top, "Last", ids.last());
    let before = top.get(b"Count").ok().and_then(number).unwrap_or(0.0) as i64;
    top.set("Count", (before + counted).max(ids.len() as i64));
    Ok(())
}

/// Replaces our bookmarks in an update of the PDF.
pub(super) fn set_bookmarks(
    inc: &mut IncrementalDocument,
    prev: &Document,
    bookmarks: &[PageBookmark],
) -> Result<(), Error> {
    let root = outline(prev);
    let all = root.map(|r| entries(prev, r)).unwrap_or_default();
    let mut ids: Vec<ObjectId> = all.iter().copied().filter(|&e| !is_ours(prev, e)).collect();
    let ours = all.len() - ids.len();
    if ours == 0 && bookmarks.is_empty() {
        return Ok(());
    }
    for &id in ids.iter().chain(&root) {
        inc.opt_clone_object_to_new_document(id)?;
    }
    let root = match root {
        Some(root) => root,
        None => {
            let catalog = link(&prev.trailer, "Root")
                .ok_or_else(|| Error::Invalid("The PDF has no catalog.".into()))?;
            inc.opt_clone_object_to_new_document(catalog)?;
            let new = &mut inc.new_document;
            let root = new.add_object(dictionary! { "Type" => "Outlines" });
            new.get_dictionary_mut(catalog)?
                .set("Outlines", Object::Reference(root));
            root
        }
    };
    let pages: Vec<ObjectId> = prev.get_pages().into_values().collect();
    let counted = bookmarks.len() as i64 - ours as i64;
    for bookmark in bookmarks {
        let Some(&page) = pages.get(bookmark.page) else {
            continue;
        };
        let top = PageGeometry::of(prev, page).to_user(Point::new(0.0, bookmark.y));
        let title = match bookmark.title.as_str() {
            "" => (bookmark.page + 1).to_string(),
            title => title.to_owned(),
        };
        let entry = dictionary! {
            "Title" => lopdf::text_string(&title),
            "Parent" => root,
            "Dest" => vec![
                page.into(),
                "XYZ".into(),
                Object::Null,
                (top.y as f32).into(),
                Object::Null,
            ],
            KEY_BOOKMARK => bookmark.y as f32,
        };
        ids.push(inc.new_document.add_object(entry));
    }
    relink(&mut inc.new_document, root, &ids, counted)
}

/// Bookmarks in a finished PDF, such as an export.
pub fn add_bookmarks(bytes: &[u8], bookmarks: &[PageBookmark]) -> Result<Vec<u8>, Error> {
    let mut inc = IncrementalDocument::load_from(bytes)?;
    let prev = inc.get_prev_documents().clone();
    set_bookmarks(&mut inc, &prev, bookmarks)?;
    let mut out = Vec::with_capacity(bytes.len() + 4096);
    inc.save_to(&mut out)?;
    Ok(out)
}

/// Whether there were any.
pub(super) fn strip_bookmarks(doc: &mut Document) -> Result<bool, Error> {
    let Some(root) = outline(doc) else {
        return Ok(false);
    };
    let all = entries(doc, root);
    let (ours, kept): (Vec<ObjectId>, Vec<ObjectId>) =
        all.into_iter().partition(|&id| is_ours(doc, id));
    if ours.is_empty() {
        return Ok(false);
    }
    if kept.is_empty() {
        doc.catalog_mut()?.remove(b"Outlines");
    } else {
        relink(doc, root, &kept, -(ours.len() as i64))?;
    }
    Ok(true)
}

pub fn read_bookmarks(bytes: &[u8]) -> Result<Vec<PageBookmark>, Error> {
    let key = KEY_BOOKMARK.as_bytes();
    if !bytes.windows(key.len()).any(|w| w == key) {
        return Ok(Vec::new());
    }
    let doc = Document::load_mem(bytes)?;
    let Some(root) = outline(&doc) else {
        return Ok(Vec::new());
    };
    let pages: Vec<ObjectId> = doc.get_pages().into_values().collect();
    let read = |id: ObjectId| {
        let entry = doc.get_dictionary(id).ok()?;
        let y = entry.get(key).ok().and_then(number)?;
        let to = entry.get(b"Dest").ok()?.as_array().ok()?;
        let to = to.first()?.as_reference().ok()?;
        let page = pages.iter().position(|&p| p == to)?;
        let title = lopdf::decode_text_string(entry.get(b"Title").ok()?).ok()?;
        let title = match title.parse() == Ok(page + 1) {
            true => String::new(),
            false => title,
        };
        Some(PageBookmark { page, y, title })
    };
    Ok(entries(&doc, root).into_iter().filter_map(read).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testpdf::make_pdf;
    use crate::{Additions, strip_ductus_annotations, write_annotations};

    fn bookmark(page: usize, title: &str) -> PageBookmark {
        PageBookmark {
            page,
            y: 100.0,
            title: title.into(),
        }
    }

    fn write(pdf: &[u8], bookmarks: &[PageBookmark]) -> Vec<u8> {
        let additions = Additions {
            bookmarks,
            ..Additions::default()
        };
        write_annotations(pdf, &additions).unwrap()
    }

    /// The titles forwards and backwards, which have to agree.
    fn titles(pdf: &[u8]) -> Vec<String> {
        let doc = Document::load_mem(pdf).unwrap();
        let Some(root) = outline(&doc) else {
            return Vec::new();
        };
        let title = |id: ObjectId| {
            lopdf::decode_text_string(doc.get_dictionary(id).unwrap().get(b"Title").unwrap())
        };
        let forwards = entries(&doc, root);
        let mut backwards = Vec::new();
        let top = doc.get_dictionary(root).unwrap();
        let mut last = link(top, "Last");
        while let Some(id) = last {
            backwards.push(id);
            last = link(doc.get_dictionary(id).unwrap(), "Prev");
        }
        backwards.reverse();
        assert_eq!(forwards, backwards);
        forwards.into_iter().map(|id| title(id).unwrap()).collect()
    }

    #[test]
    fn bookmarks_come_back_and_can_go() {
        let pdf = make_pdf(&[(300.0, 400.0, 0), (300.0, 400.0, 90)]);
        let marks = [bookmark(0, "Über α"), bookmark(1, "")];
        let saved = write(&pdf, &marks);
        assert_eq!(read_bookmarks(&saved).unwrap(), marks);
        assert_eq!(titles(&saved), ["Über α", "2"]);
        // Replaced, not added to.
        let again = write(&saved, &marks[..1]);
        assert_eq!(titles(&again), ["Über α"]);
        assert!(titles(&strip_ductus_annotations(&again).unwrap()).is_empty());
        assert!(titles(&write(&again, &[])).is_empty());
    }

    #[test]
    fn the_pdfs_own_contents_stay() {
        let mut doc = Document::load_mem(&make_pdf(&[(300.0, 400.0, 0); 2])).unwrap();
        let pages: Vec<ObjectId> = doc.get_pages().into_values().collect();
        let [root, one, two] = std::array::from_fn(|_| doc.new_object_id());
        for (id, entry) in [
            (
                root,
                dictionary! { "First" => one, "Last" => two, "Count" => 2 },
            ),
            (
                one,
                dictionary! {
                    "Title" => Object::string_literal("One"), "Parent" => root, "Next" => two,
                    "Dest" => vec![pages[0].into(), "Fit".into()],
                },
            ),
            (
                two,
                dictionary! {
                    "Title" => Object::string_literal("Two"), "Parent" => root, "Prev" => one,
                    "Dest" => vec![pages[1].into(), "Fit".into()],
                },
            ),
        ] {
            doc.set_object(id, entry);
        }
        doc.catalog_mut().unwrap().set("Outlines", root);
        let mut pdf = Vec::new();
        doc.save_to(&mut pdf).unwrap();
        let saved = write(&pdf, &[bookmark(1, "Mine")]);
        assert_eq!(titles(&saved), ["One", "Two", "Mine"]);
        assert_eq!(read_bookmarks(&saved).unwrap(), [bookmark(1, "Mine")]);
        // Another program rewrote the file, so ours are ordinary objects in it now.
        let mut doc = Document::load_mem(&saved).unwrap();
        let mut theirs = Vec::new();
        doc.trailer.remove(b"DuctusBase");
        doc.save_to(&mut theirs).unwrap();
        assert_eq!(titles(&write(&theirs, &[])), ["One", "Two"]);
        assert_eq!(
            titles(&strip_ductus_annotations(&theirs).unwrap()),
            ["One", "Two"]
        );
    }
}
