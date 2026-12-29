//! Everything on a note drawn into the pages of a PDF, stacked as on screen.

use crate::content::{draw, fill, picture_at};
use crate::overlay::{PageForm, add_page_forms};
use crate::tree::{PageGeometry, PageParts, compressed, page_ids, rect_object, saved};
use crate::{Error, PdfImage};
use ductus_core::{Document, ItemRef, StrokeId, Tool, stack_sheets};
use ductus_ink::item_rect;
use kurbo::{Affine, BezPath, Rect, Shape};
use lopdf::{Dictionary, ObjectId, dictionary};
use std::collections::HashMap;

/// A page for the app to lay text boxes out on: these can be drawn at once.
#[derive(Debug, Clone, PartialEq)]
pub struct TextPage {
    /// The page of the PDF.
    pub page: usize,
    pub texts: Vec<StrokeId>,
}

/// Text boxes among `items`, bottom first, that can be drawn at once: only what they don't touch
/// is stacked between them. With each run, where among the items it is drawn.
pub(crate) fn text_runs(items: &[ItemRef]) -> Vec<(usize, Vec<StrokeId>)> {
    let mut runs: Vec<(usize, Vec<StrokeId>)> = Vec::new();
    // What was stacked on the current run since it began.
    let mut above: Vec<Rect> = Vec::new();
    for (at, item) in items.iter().enumerate() {
        let rect = item_rect(*item);
        if !matches!(item, ItemRef::Text(_)) {
            if !runs.is_empty() {
                above.push(rect);
            }
            continue;
        }
        match runs.last_mut() {
            Some((_, run)) if !above.iter().any(|r| r.overlaps(rect)) => run.push(item.id()),
            _ => {
                runs.push((at, vec![item.id()]));
                above.clear();
            }
        }
    }
    runs
}

fn text_pages<'a>(pages: impl Iterator<Item = Vec<ItemRef<'a>>>) -> Vec<TextPage> {
    pages
        .enumerate()
        .flat_map(|(page, items)| {
            let runs = text_runs(&items).into_iter();
            runs.map(move |(_, texts)| TextPage { page, texts })
        })
        .collect()
}

fn on_area<'a>(items: &[ItemRef<'a>], area: Rect) -> Vec<ItemRef<'a>> {
    let mut on = items.to_vec();
    on.retain(|i| item_rect(*i).overlaps(area));
    on
}

/// The pages of text `add_layers` expects.
pub fn text_pages_of_export(doc: &Document, areas: &[Rect]) -> Vec<TextPage> {
    let items = doc.items();
    text_pages(areas.iter().map(|&area| on_area(&items, area)))
}

/// The pages of text for a PDF written on directly, whose ink always lies on top.
pub fn text_pages_in_place(doc: &Document) -> Vec<TextPage> {
    let sheets = stack_sheets(doc.pdf_sheets());
    let mut pages = vec![Vec::new(); sheets.len()];
    for item in doc.items() {
        if !matches!(item, ItemRef::Stroke(_))
            && let Some(page) = item.sheet(&sheets)
        {
            pages[page].push(item);
        }
    }
    text_pages(pages.into_iter())
}

/// Ink stacked without anything else between: highlights go beneath, as on screen.
#[derive(Default)]
struct InkRun {
    content: [String; 2],
    states: Dictionary,
}

impl InkRun {
    fn add(&mut self, outline: &BezPath, style: &ductus_core::StrokeStyle) {
        let alpha = style.color.a;
        let (kind, layer) = match style.tool {
            Tool::Highlighter => ("Mark", 0),
            Tool::Pen => ("Pen", 1),
        };
        let name = format!("{kind}{}", (alpha * 1000.0).round());
        let mut state = dictionary! { "Type" => "ExtGState", "ca" => alpha, "CA" => alpha };
        if style.tool == Tool::Highlighter {
            state.set("BM", "Multiply");
        }
        self.states.set(name.as_str(), state);
        let content = &mut self.content[layer];
        content.push_str(&format!("q\n/{name} gs\n"));
        fill(content, outline, style.color);
        content.push_str("Q\n");
    }

    /// Draws the run and starts another.
    fn flush(
        &mut self,
        pdf: &mut lopdf::Document,
        parts: &mut PageParts,
        page: Rect,
        content: &mut String,
    ) {
        if self.states.is_empty() {
            return;
        }
        let run = std::mem::take(self);
        let form = dictionary! {
            "Type" => "XObject",
            "Subtype" => "Form",
            "BBox" => rect_object(page),
            "Resources" => dictionary! { "ExtGState" => run.states },
        };
        let form = pdf.add_object(compressed(form, run.content.concat().into_bytes()));
        draw(content, &parts.add("DxInk", form), Affine::IDENTITY);
    }
}

/// Draws the note over a PDF with a page per area. `text` has the text boxes laid out, on the
/// pages `text_pages_of_export` names.
pub fn add_layers(
    base: &[u8],
    doc: &Document,
    areas: &[Rect],
    image: &dyn Fn(&str) -> Option<PdfImage>,
    text: &[u8],
) -> Result<Vec<u8>, Error> {
    let mut pdf = lopdf::Document::load_mem(base)?;
    let forms = match text {
        [] => Vec::new(),
        text => add_page_forms(&mut pdf, text)?,
    };
    let mut forms = forms.into_iter();
    let items = doc.items();
    let outlines: HashMap<StrokeId, BezPath> = doc
        .strokes()
        .iter()
        .map(|s| (s.id, ductus_ink::outline(&s.points, &s.style)))
        .collect();
    let mut images: HashMap<&str, Option<ObjectId>> = HashMap::new();
    for (page, &area) in page_ids(&pdf).into_iter().zip(areas) {
        let on_page = on_area(&items, area);
        let texts: HashMap<usize, PageForm> = text_runs(&on_page)
            .into_iter()
            .filter_map(|(at, _)| Some((at, forms.next()?)))
            .collect();
        if on_page.is_empty() {
            continue;
        }
        let geometry = PageGeometry::of(&pdf, page);
        let to_user = geometry.to_user() * Affine::translate(-area.origin().to_vec2());
        let mut parts = PageParts::of(&pdf, page);
        let mut content = String::new();
        let mut run = InkRun::default();
        for (at, item) in on_page.into_iter().enumerate() {
            if let ItemRef::Stroke(s) = item {
                let outline = &outlines[&s.id];
                if outline.bounding_box().overlaps(area) {
                    run.add(&(to_user * outline), &s.style);
                }
                continue;
            }
            if matches!(item, ItemRef::Text(_)) && !texts.contains_key(&at) {
                continue;
            }
            run.flush(&mut pdf, &mut parts, geometry.area, &mut content);
            match item {
                ItemRef::Image(i) => {
                    let id = *images
                        .entry(&i.source)
                        .or_insert_with(|| Some(image(&i.source)?.add_to(&mut pdf)));
                    if let Some(id) = id {
                        draw(
                            &mut content,
                            &parts.add("DxIm", id),
                            to_user * picture_at(i),
                        );
                    }
                }
                ItemRef::Math(m) => {
                    for (path, color) in ductus_math::outlines(m) {
                        fill(&mut content, &(to_user * path), color);
                    }
                }
                ItemRef::Text(_) => {
                    let form = texts[&at];
                    draw(
                        &mut content,
                        &parts.add("DxText", form.id),
                        form.at(&geometry),
                    );
                }
                ItemRef::Stroke(_) => {}
            }
        }
        run.flush(&mut pdf, &mut parts, geometry.area, &mut content);
        parts.draw(&mut pdf, Dictionary::new(), &content);
        parts.write(pdf.get_dictionary_mut(page)?);
    }
    saved(&mut pdf)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ductus_core::{Image, Item, PageSettings, TextBox};

    fn text(x: f64, y: f64) -> Item {
        Item::Text(TextBox {
            id: StrokeId(0),
            markdown: "text".into(),
            x,
            y,
            width: 100.0,
            height: 20.0,
            angle: 0.0,
            scale: 1.0,
        })
    }

    fn picture(x: f64, y: f64) -> Item {
        Item::Image(Image {
            id: StrokeId(0),
            source: "a.png".into(),
            x,
            y,
            width: 100.0,
            height: 100.0,
            angle: 0.0,
        })
    }

    #[test]
    fn text_is_split_only_around_what_lies_between() {
        let runs = |items: Vec<Item>| {
            let doc = Document::with_items(PageSettings::default(), items);
            let runs = text_runs(&doc.items());
            runs.into_iter()
                .map(|(at, texts)| (at, texts.iter().map(|t| t.0).collect::<Vec<_>>()))
                .collect::<Vec<_>>()
        };
        let far = || picture(1000.0, 1000.0);
        assert_eq!(runs(vec![picture(0.0, 0.0)]), []);
        assert_eq!(
            runs(vec![text(0.0, 0.0), far(), text(0.0, 50.0)]),
            [(0, vec![1, 3])]
        );
        // The second text lies on a picture that lies on the first.
        assert_eq!(
            runs(vec![text(0.0, 0.0), picture(0.0, 0.0), text(0.0, 50.0)]),
            [(0, vec![1]), (2, vec![3])]
        );
        assert_eq!(
            runs(vec![far(), text(0.0, 0.0), picture(0.0, 0.0)]),
            [(1, vec![2])]
        );
    }
}
