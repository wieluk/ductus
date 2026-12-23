//! Finding things in a PDF and putting pages together.

use crate::Error;
use ductus_core::UNITS_PER_POINT;
use kurbo::{Affine, Rect};
use lopdf::{Dictionary, Document, Object, ObjectId, Stream, dictionary};

pub(crate) fn number(o: &Object) -> Option<f64> {
    match o {
        Object::Integer(i) => Some(*i as f64),
        Object::Real(r) => Some(f64::from(*r)),
        _ => None,
    }
}

pub(crate) fn number_at(dict: &Dictionary, key: &[u8]) -> Option<f64> {
    dict.get(key).ok().and_then(number)
}

/// A string or a name.
pub(crate) fn text_at(dict: &Dictionary, key: &[u8]) -> Option<String> {
    match dict.get(key).ok()? {
        Object::String(bytes, _) | Object::Name(bytes) => {
            Some(String::from_utf8_lossy(bytes).into_owned())
        }
        _ => None,
    }
}

/// The object, also when it is given by reference.
pub(crate) fn resolve<'a>(doc: &'a Document, object: &'a Object) -> Option<&'a Object> {
    doc.dereference(object).ok().map(|(_, o)| o)
}

pub(crate) fn dictionary_at<'a>(
    doc: &'a Document,
    dict: &'a Dictionary,
    key: &[u8],
) -> Option<&'a Dictionary> {
    resolve(doc, dict.get(key).ok()?)?.as_dict().ok()
}

/// What the page has under `key`, itself or from the page tree above it.
pub(crate) fn inherited<'a>(doc: &'a Document, page: ObjectId, key: &[u8]) -> Option<&'a Object> {
    let mut id = page;
    for _ in 0..32 {
        let dict = doc.get_dictionary(id).ok()?;
        if let Ok(value) = dict.get(key) {
            return resolve(doc, value);
        }
        id = dict.get(b"Parent").ok()?.as_reference().ok()?;
    }
    None
}

pub(crate) fn resources(doc: &Document, page: ObjectId) -> Option<&Dictionary> {
    inherited(doc, page, b"Resources")?.as_dict().ok()
}

pub(crate) fn page_ids(doc: &Document) -> Vec<ObjectId> {
    doc.get_pages().into_values().collect()
}

/// What a page draws, to be changed and written back.
pub(crate) struct PageParts {
    pub(crate) contents: Vec<Object>,
    pub(crate) xobjects: Dictionary,
    resources: Dictionary,
}

impl PageParts {
    pub(crate) fn of(doc: &Document, page: ObjectId) -> Self {
        let contents = doc
            .get_dictionary(page)
            .ok()
            .and_then(|d| d.get(b"Contents").ok());
        let resources = resources(doc, page).cloned().unwrap_or_default();
        Self {
            // One stream, or an array of them, either given by reference.
            contents: match contents.map(|c| (c, resolve(doc, c))) {
                Some((_, Some(Object::Array(items)))) => items.clone(),
                Some((one, _)) => vec![one.clone()],
                None => Vec::new(),
            },
            xobjects: dictionary_at(doc, &resources, b"XObject")
                .cloned()
                .unwrap_or_default(),
            resources,
        }
    }

    /// Adds an XObject under a name the page doesn't use yet.
    pub(crate) fn add(&mut self, base: &str, id: ObjectId) -> String {
        let name = (0..)
            .map(|i| format!("{base}{i}"))
            .find(|name| !self.xobjects.has(name.as_bytes()))
            .expect("an unused name");
        self.xobjects.set(name.as_str(), id);
        name
    }

    /// Puts `content` on top, safe from the graphics state the page leaves behind.
    pub(crate) fn draw(&mut self, doc: &mut Document, wrap: Dictionary, content: &str) -> ObjectId {
        let open = doc.add_object(Stream::new(wrap, b"q".to_vec()));
        let ours = format!("Q\n{content}").into_bytes();
        let ours = doc.add_object(Stream::new(Dictionary::new(), ours));
        self.contents.insert(0, open.into());
        self.contents.push(ours.into());
        ours
    }

    pub(crate) fn write(mut self, page: &mut Dictionary) {
        self.resources.set("XObject", self.xobjects);
        page.set("Resources", self.resources);
        page.set("Contents", self.contents);
    }
}

pub(crate) struct PageGeometry {
    pub(crate) area: Rect,
    /// Clockwise degrees.
    pub(crate) rotate: i64,
}

impl PageGeometry {
    pub(crate) fn of(doc: &Document, page: ObjectId) -> Self {
        let numbers = |key: &[u8]| -> Option<Vec<f64>> {
            let array = inherited(doc, page, key)?.as_array().ok()?;
            Some(array.iter().filter_map(number).collect())
        };
        let area = match numbers(b"CropBox")
            .or_else(|| numbers(b"MediaBox"))
            .as_deref()
        {
            Some(&[x0, y0, x1, y1]) => Rect::new(x0, y0, x1, y1).abs(),
            _ => Rect::new(0.0, 0.0, 612.0, 792.0),
        };
        let rotate = inherited(doc, page, b"Rotate")
            .and_then(number)
            .map_or(0, |r| (r as i64).rem_euclid(360));
        Self { area, rotate }
    }

    /// From the page as shown, in document units, to the PDF's own space.
    pub(crate) fn to_user(&self) -> Affine {
        let Rect { x0, y0, x1, y1 } = self.area;
        let turned = match self.rotate {
            90 => [0.0, 1.0, 1.0, 0.0, x0, y0],
            180 => [-1.0, 0.0, 0.0, 1.0, x1, y0],
            270 => [0.0, -1.0, -1.0, 0.0, x1, y1],
            _ => [1.0, 0.0, 0.0, -1.0, x0, y1],
        };
        Affine::new(turned) * Affine::scale(1.0 / UNITS_PER_POINT)
    }
}

/// The first page's width and height in points.
pub fn first_page_size(bytes: &[u8]) -> Option<(f64, f64)> {
    if !bytes.starts_with(b"%PDF") {
        return None;
    }
    let doc = Document::load_mem(bytes).ok()?;
    let page = *page_ids(&doc).first()?;
    Some(PageGeometry::of(&doc, page).area.size().into())
}

pub(crate) fn rect_object(r: Rect) -> Object {
    let values = [r.x0, r.y0, r.x1, r.y1].map(|v| Object::Real(v as f32));
    Object::Array(values.into())
}

pub(crate) fn compressed(dict: Dictionary, data: Vec<u8>) -> Stream {
    let mut stream = Stream::new(dict, data);
    // Uncompressed is still valid, just larger.
    let _ = stream.compress();
    stream
}

/// A page outside of a page tree.
pub(crate) fn page(area: Rect, contents: ObjectId, resources: Dictionary) -> Dictionary {
    dictionary! {
        "Type" => "Page",
        "MediaBox" => rect_object(area),
        "Resources" => resources,
        "Contents" => contents,
    }
}

pub(crate) fn blank_page(doc: &mut Document, area: Rect) -> Dictionary {
    let contents = doc.add_object(Stream::new(Dictionary::new(), Vec::new()));
    page(area, contents, Dictionary::new())
}

/// Moves what the page has from its page tree onto the page itself.
pub(crate) fn keep_inherited(doc: &mut Document, page: ObjectId) -> Result<(), Error> {
    for key in [&b"MediaBox"[..], b"CropBox", b"Resources", b"Rotate"] {
        if let Some(value) = inherited(doc, page, key).cloned() {
            let dict = doc.get_dictionary_mut(page)?;
            if !dict.has(key) {
                dict.set(key, value);
            }
        }
    }
    doc.get_dictionary_mut(page)?.remove(b"Parent");
    Ok(())
}

/// Makes `root` the page tree, with just these pages.
pub(crate) fn set_pages(
    doc: &mut Document,
    root: ObjectId,
    pages: &[ObjectId],
) -> Result<(), Error> {
    for &page in pages {
        doc.get_dictionary_mut(page)?.set("Parent", root);
    }
    let kids: Vec<Object> = pages.iter().map(|&p| p.into()).collect();
    let count = kids.len() as i64;
    doc.set_object(
        root,
        dictionary! { "Type" => "Pages", "Kids" => kids, "Count" => count },
    );
    Ok(())
}

/// Finishes a new PDF.
pub(crate) fn with_pages(mut doc: Document, pages: &[ObjectId]) -> Result<Vec<u8>, Error> {
    let root = doc.new_object_id();
    set_pages(&mut doc, root, pages)?;
    let catalog = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => root });
    doc.trailer.set("Root", catalog);
    // Joined PDFs leave their catalogs and page trees behind.
    doc.prune_objects();
    saved(&mut doc)
}

pub(crate) fn saved(doc: &mut Document) -> Result<Vec<u8>, Error> {
    let mut out = Vec::new();
    doc.save_to(&mut out)?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_tree_that_loops_ends() {
        let mut doc = Document::with_version("1.7");
        let page = doc.new_object_id();
        doc.set_object(page, dictionary! { "Type" => "Page", "Parent" => page });
        assert!(resources(&doc, page).is_none());
    }
}
