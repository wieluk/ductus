use crate::content::{op, rect, rgb};
use crate::tree::{compressed, page, with_pages};
use crate::{Error, PageBookmark, PageInk, PlacedObject};
use ductus_core::{
    Bookmark, Document, Item, ItemRef, Moment, PageKind, PatternStyle, Png, SheetRect, StrokeId,
    UNITS_PER_MM, UNITS_PER_POINT, sheet_at, stack_sheets,
};
use ductus_ink::item_rect;
use kurbo::{Affine, Point, Rect, Size};
use lopdf::Dictionary;
use std::collections::HashMap;

const A4: Size = Size::new(210.0 * UNITS_PER_MM, 297.0 * UNITS_PER_MM);

pub fn page_areas(doc: &Document) -> Vec<Rect> {
    let sheets = doc.sheets(0);
    if !sheets.is_empty() && doc.settings().kind != PageKind::Endless {
        return sheets
            .into_iter()
            .map(|(x, y, w, h)| Rect::new(x, y, x + w, y + h))
            .collect();
    }
    let Some(content) = doc.unordered().map(item_rect).reduce(|a, b| a.union(b)) else {
        return vec![A4.to_rect()];
    };
    let content = content.inflate(24.0, 24.0);
    let width = content.width().max(A4.width / 2.0);
    let height = width * A4.height / A4.width;
    let count = (content.height() / height).ceil().max(1.0) as usize;
    (0..count)
        .map(|i| {
            let y = content.y0 + i as f64 * height;
            Rect::new(content.x0, y, content.x0 + width, y + height)
        })
        .collect()
}

/// A page of the PDF as an area of the document.
struct Page {
    area: Rect,
    /// From the document to the page, in points with y up.
    to_page: Affine,
    content: String,
}

impl Page {
    fn new(area: Rect) -> Self {
        let scale = 1.0 / UNITS_PER_POINT;
        let (x, y) = (-area.x0 * scale, area.y1 * scale);
        Self {
            area,
            to_page: Affine::new([scale, 0.0, 0.0, -scale, x, y]),
            content: String::new(),
        }
    }

    fn line(&mut self, (x0, y0, x1, y1): (f64, f64, f64, f64)) {
        for ((x, y), name) in [((x0, y0), "m"), ((x1, y1), "l")] {
            let p = self.to_page * Point::new(x, y);
            op(&mut self.content, &[p.x, p.y], name);
        }
    }

    fn fill_rect(&mut self, r: Rect) {
        rect(&mut self.content, self.to_page.transform_rect_bbox(r));
    }

    fn pattern(&mut self, doc: &Document) {
        let settings = doc.settings();
        let bg = &settings.background;
        if bg.pattern == PatternStyle::Blank || bg.spacing <= 0.0 {
            return;
        }
        let Rect { x0, y0, x1, y1 } = self.area;
        let ruling = settings.ruling((x0, y0, x1, y1));
        if !ruling.marks.is_empty() {
            op(&mut self.content, &rgb(ductus_core::MARGIN_LINE), "RG");
            op(&mut self.content, &[0.6], "w");
            for &mark in &ruling.marks {
                self.line(mark);
            }
            op(&mut self.content, &[], "S");
        }
        op(&mut self.content, &rgb(bg.ink), "rg");
        op(&mut self.content, &rgb(bg.ink), "RG");
        op(&mut self.content, &[0.4], "w");
        let (x0, y0, x1, y1) = ruling.area;
        let steps = |lo: f64, hi: f64, origin: f64| {
            let first = ((lo - origin) / bg.spacing).floor() as i64 + 1;
            let last = ((hi - origin) / bg.spacing).ceil() as i64 - 1;
            (first..=last).map(move |k| (k, origin + k as f64 * bg.spacing))
        };
        let rows = steps(y0, y1, ruling.origin.1).filter(|(k, _)| bg.pattern.has_row(*k));
        let columns = steps(x0, x1, ruling.origin.0);
        match bg.pattern {
            PatternStyle::Dotted => {
                let r = 0.6 * UNITS_PER_POINT;
                for (_, y) in rows {
                    for (_, x) in columns.clone() {
                        self.fill_rect(Rect::new(x - r, y - r, x + r, y + r));
                    }
                }
                op(&mut self.content, &[], "f");
                return;
            }
            PatternStyle::Isometric => {
                for l in ductus_core::isometric_lines(bg.spacing, ruling.origin, ruling.area) {
                    self.line(l);
                }
            }
            _ => {
                for (_, y) in rows {
                    self.line((x0, y, x1, y));
                }
                if bg.pattern == PatternStyle::Grid {
                    for (_, x) in columns {
                        self.line((x, y0, x, y1));
                    }
                }
            }
        }
        op(&mut self.content, &[], "S");
    }

    fn add_to(self, pdf: &mut lopdf::Document) -> lopdf::ObjectId {
        let contents = pdf.add_object(compressed(Dictionary::new(), self.content.into_bytes()));
        let size = self.to_page.transform_rect_bbox(self.area);
        pdf.add_object(page(size, contents, Dictionary::new()))
    }
}

/// The pages of a note before anything is written on them.
pub fn paper_pages(doc: &Document) -> Result<Vec<u8>, Error> {
    let mut pdf = lopdf::Document::with_version("1.7");
    let mut pages = Vec::new();
    for area in page_areas(doc) {
        let mut page = Page::new(area);
        op(
            &mut page.content,
            &rgb(doc.settings().background.paper),
            "rg",
        );
        page.fill_rect(area);
        op(&mut page.content, &[], "f");
        page.pattern(doc);
        pages.push(page.add_to(&mut pdf));
    }
    with_pages(pdf, &pages)
}

/// Where each item lies in the stack.
fn ranks(doc: &Document) -> HashMap<StrokeId, usize> {
    let items = doc.items().into_iter().enumerate();
    items.map(|(rank, item)| (item.id(), rank)).collect()
}

/// Each stroke belongs to the sheet holding its first point.
pub fn ink_by_page(doc: &Document) -> Vec<PageInk> {
    let sheets = stack_sheets(doc.pdf_sheets());
    let ranks = ranks(doc);
    let mut ink: Vec<PageInk> = doc
        .strokes()
        .iter()
        .filter_map(|stroke| {
            let page = ItemRef::Stroke(stroke).sheet(&sheets)?;
            let mut stroke = stroke.clone();
            stroke.shift(-sheets[page].0, -sheets[page].1);
            let at = doc.moment(stroke.id);
            Some(PageInk {
                page,
                order: ranks[&stroke.id],
                stroke,
                at,
            })
        })
        .collect();
    ink.sort_by_key(|i| i.order);
    ink
}

/// Text boxes, formulas and pictures of a PDF written in place, by page in page units.
pub fn objects_by_page(doc: &Document, picture: &dyn Fn(&str) -> Option<Png>) -> Vec<PlacedObject> {
    let sheets = stack_sheets(doc.pdf_sheets());
    doc.items()
        .into_iter()
        .enumerate()
        .filter_map(|(order, item)| {
            let png = match item {
                ItemRef::Stroke(_) => return None,
                ItemRef::Image(i) => picture(&i.source)?,
                _ => Png::default(),
            };
            let page = item.sheet(&sheets)?;
            Some(PlacedObject {
                page,
                order,
                item: item.to_item().moved(-sheets[page].0, -sheets[page].1),
                png,
                at: doc.moment(item.id()),
            })
        })
        .collect()
}

/// Ink and objects read from a PDF, placed on its stacked sheets, bottom first.
pub fn document_items(
    sizes: &[(f64, f64)],
    ink: Vec<PageInk>,
    objects: Vec<PlacedObject>,
) -> Vec<(Item, Option<Moment>)> {
    let sheets = stack_sheets(sizes);
    let objects = objects.into_iter().map(|o| (o.page, o.order, o.item, o.at));
    let ink = ink
        .into_iter()
        .map(|i| (i.page, i.order, Item::Stroke(i.stroke), i.at));
    // Without an order, ink lies on the rest, as other readers show it.
    let mut items: Vec<_> = objects.chain(ink).collect();
    items.sort_by_key(|&(page, order, ..)| (page, order));
    items
        .into_iter()
        .filter_map(|(page, _, item, at)| {
            let &(x, y, _, _) = sheets.get(page)?;
            Some((item.moved(x, y), at))
        })
        .collect()
}

/// `areas` are the pages of the PDF as they lie on the document.
pub fn bookmarks_by_page(doc: &Document, areas: &[SheetRect]) -> Vec<PageBookmark> {
    doc.bookmarks()
        .iter()
        .filter_map(|b| {
            let page = sheet_at(areas, b.y)?;
            Some(PageBookmark {
                page,
                y: b.y - areas[page].1,
                title: b.title.clone(),
            })
        })
        .collect()
}

pub fn document_bookmarks(sizes: &[(f64, f64)], bookmarks: Vec<PageBookmark>) -> Vec<Bookmark> {
    let sheets = stack_sheets(sizes);
    bookmarks
        .into_iter()
        .filter_map(|b| {
            let &(x, y, _, _) = sheets.get(b.page)?;
            Some(Bookmark {
                x,
                y: y + b.y,
                title: b.title,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use ductus_core::{
        InkPoint, Orientation, PageSettings, PaperSize, SHEET_GAP, Stroke, StrokeStyle,
    };

    fn export_notes(doc: &Document) -> Vec<u8> {
        let base = paper_pages(doc).unwrap();
        crate::add_layers(&base, doc, &page_areas(doc), &|_| None, &[]).unwrap()
    }

    fn stroke(y: f64) -> Stroke {
        Stroke {
            id: StrokeId(0),
            style: StrokeStyle::default(),
            points: (0..10)
                .map(|i| InkPoint::at(100.0 + f64::from(i) * 10.0, y))
                .collect(),
        }
    }

    #[test]
    fn paper_pages_export_one_pdf_page_per_sheet() {
        let a4 = PageSettings {
            kind: PageKind::Paper {
                size: PaperSize::A4,
                orientation: Orientation::Portrait,
            },
            ..PageSettings::default()
        };
        let sheet = 297.0 * UNITS_PER_MM + SHEET_GAP;
        let doc = Document::with_contents(a4, [stroke(100.0), stroke(sheet + 100.0)]);
        let pdf = export_notes(&doc);
        let back = lopdf::Document::load_mem(&pdf).unwrap();
        assert_eq!(back.get_pages().len(), 2);
    }

    #[test]
    fn ink_moves_between_document_and_page_coordinates() {
        let sizes = vec![(800.0, 600.0), (800.0, 600.0)];
        let mut doc = Document::with_contents(
            PageSettings {
                kind: PageKind::Pdf,
                ..PageSettings::default()
            },
            [stroke(50.0), stroke(600.0 + SHEET_GAP + 50.0)],
        );
        doc.set_pdf_sheets(sizes.clone());
        let ink = ink_by_page(&doc);
        assert_eq!(ink.iter().map(|i| i.page).collect::<Vec<_>>(), [0, 1]);
        assert!((ink[1].stroke.points[0].y - 50.0).abs() < 1e-9);
        let back = document_items(&sizes, ink, Vec::new());
        let Item::Stroke(second) = &back[1].0 else {
            panic!("a stroke")
        };
        assert!((second.points[0].y - (600.0 + SHEET_GAP + 50.0)).abs() < 1e-9);
    }

    #[test]
    fn a_turned_picture_is_saved_on_the_page_that_shows_it() {
        let picture = ductus_core::Image {
            id: StrokeId(0),
            source: "a.png".into(),
            x: 100.0,
            y: 600.0 + SHEET_GAP + 4.0,
            width: 200.0,
            height: 50.0,
            angle: 90.0,
        };
        let mut doc = Document::with_contents(PageSettings::default(), []).with([picture]);
        doc.set_pdf_sheets(vec![(800.0, 600.0); 2]);
        let objects = objects_by_page(&doc, &|_| Some(Png::default()));
        assert_eq!(objects.iter().map(|o| o.page).collect::<Vec<_>>(), [1]);
    }

    #[test]
    fn exported_ink_renders_where_it_was_written() {
        if crate::engine().is_err() {
            assert!(
                std::env::var_os("DUCTUS_PDFIUM").is_none(),
                "pdfium expected"
            );
            return;
        }
        let a5 = PageSettings {
            kind: PageKind::Paper {
                size: PaperSize::A5,
                orientation: Orientation::Portrait,
            },
            background: ductus_core::PageBackground {
                pattern: PatternStyle::Lined,
                spacing: 30.0,
                ..ductus_core::PageBackground::default()
            },
        };
        let doc = Document::with_contents(a5, [stroke(100.0)]);
        let file = crate::PdfFile::open(export_notes(&doc)).unwrap();
        let (w, h) = file.page_sizes()[0];
        let mut pixmap = tiny_skia::Pixmap::new(w.ceil() as u32, h.ceil() as u32).unwrap();
        file.render_into(0, &mut pixmap, (0.0, 0.0), 1.0).unwrap();
        if let Ok(dir) = std::env::var("DUCTUS_SHOTS") {
            pixmap
                .save_png(format!("{dir}/pdf-export-notes.png"))
                .unwrap();
        }
        let ink = pixmap.pixel(150, 100).unwrap().demultiply();
        assert!(ink.red() < 80, "ink at (150, 100)");
        // Lines start below the heading room (25 mm), one every 30 units.
        let ruling = a5.ruling((0.0, 0.0, w, h));
        let (top, left) = (ruling.origin.1, ruling.marks[0].0);
        // The pixmap is in page units, like the margins.
        let y = (top + 30.0).round() as u32;
        let line = pixmap.pixel(150, y).unwrap().demultiply();
        assert!(line.red() < 235, "ruled line at y = {y}");
        let above = pixmap.pixel(150, 20).unwrap().demultiply();
        assert!(above.red() > 235, "no line in the heading room");
        let x = left.round() as u32;
        let margin = pixmap.pixel(x, 20).unwrap().demultiply();
        assert!(
            margin.red() > margin.blue() + 20,
            "the red margin line at x = {x}"
        );
    }

    #[test]
    fn every_template_shows_in_the_pdf() {
        if crate::engine().is_err() {
            return;
        }
        // Darkness of the ink-coloured pattern along a column and a row of the sheet.
        let marked = |pattern| {
            let settings = PageSettings {
                kind: PageKind::Paper {
                    size: PaperSize::A5,
                    orientation: Orientation::Portrait,
                },
                background: ductus_core::PageBackground {
                    pattern,
                    spacing: 30.0,
                    ..ductus_core::PageBackground::default()
                },
            };
            let doc = Document::with_contents(settings, []);
            let file = crate::PdfFile::open(export_notes(&doc)).unwrap();
            let (w, h) = file.page_sizes()[0];
            let mut pixmap = tiny_skia::Pixmap::new(w.ceil() as u32, h.ceil() as u32).unwrap();
            file.render_into(0, &mut pixmap, (0.0, 0.0), 1.0).unwrap();
            let dark = |x: u32, y: u32| pixmap.pixel(x, y).unwrap().green() < 235;
            // Neighbouring dark pixels are one line.
            let lines = |on: Vec<bool>| on.windows(2).filter(|w| !w[0] && w[1]).count();
            (
                lines((0..pixmap.height()).map(|y| dark(300, y)).collect()),
                lines((0..pixmap.width()).map(|x| dark(x, 400)).collect()),
            )
        };
        // Every paper sheet has the red margin line.
        assert_eq!(marked(PatternStyle::Blank), (0, 1));
        let staves = marked(PatternStyle::Music).0;
        assert!(staves >= 5 && staves % 5 == 0, "{staves} staff lines");
        let (rows, columns) = marked(PatternStyle::Cornell);
        assert!(rows > 10 && columns >= 1, "{rows} rows, {columns} columns");
        let (_, slanted) = marked(PatternStyle::Isometric);
        assert!(slanted > 20, "{slanted} lines across");
    }
}
