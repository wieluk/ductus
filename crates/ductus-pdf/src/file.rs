use crate::{Error, engine};
use ductus_core::UNITS_PER_POINT;
use ductus_render::{PageChar, SheetPainter, Viewport};
use kurbo::{Point, Rect};
use pdfium_render::prelude::*;
use std::rc::Rc;
use tiny_skia::Pixmap;

pub struct PdfFile {
    document: PdfDocument<'static>,
    sizes: Vec<(f64, f64)>,
}

impl PdfFile {
    pub fn open(bytes: Vec<u8>) -> Result<Self, Error> {
        let document = engine()?.load_pdf_from_byte_vec(bytes, None)?;
        // Sizes without loading each page: loading parses its content, slow for scans.
        let sizes = document
            .pages()
            .page_sizes()?
            .iter()
            .map(|size| {
                (
                    f64::from(size.width().value) * UNITS_PER_POINT,
                    f64::from(size.height().value) * UNITS_PER_POINT,
                )
            })
            .collect();
        Ok(Self { document, sizes })
    }

    pub fn page_count(&self) -> usize {
        self.sizes.len()
    }

    pub fn page_sizes(&self) -> &[(f64, f64)] {
        &self.sizes
    }

    pub fn render_into(
        &self,
        index: usize,
        pixmap: &mut Pixmap,
        origin: (f64, f64),
        scale: f64,
    ) -> Result<(), Error> {
        let &(w, h) = self
            .sizes
            .get(index)
            .ok_or_else(|| Error::Invalid(format!("no page {index}")))?;
        let page = self.document.pages().get(index as PdfPageIndex)?;
        let (pw, ph) = ((w * scale).round() as i32, (h * scale).round() as i32);
        let (ox, oy) = (origin.0.round() as i32, origin.1.round() as i32);
        let (bw, bh) = (pixmap.width() as i32, pixmap.height() as i32);
        let (x0, y0) = (ox.max(0), oy.max(0));
        let (x1, y1) = ((ox + pw).min(bw), (oy + ph).min(bh));
        if x0 >= x1 || y0 >= y1 {
            return Ok(());
        }
        let mut bitmap = PdfBitmap::empty(bw, bh, PdfBitmapFormat::BGRA)?;
        let config = PdfRenderConfig::new()
            .set_target_size(pw, ph)
            .set_origin(ox, oy)
            .render_annotations(true)
            .set_clear_color(PdfColor::WHITE)
            // Explicit although it is the default: the copy below depends on it.
            .set_reverse_byte_order(true);
        page.render_into_bitmap_with_config(&mut bitmap, &config)?;

        let src = bitmap.as_raw_bytes();
        let stride = bw as usize * 4;
        let dst = pixmap.data_mut();
        for y in y0..y1 {
            let row = y as usize * stride;
            for x in x0..x1 {
                let i = row + x as usize * 4;
                let a = u16::from(src[i + 3]);
                let pm = |c: u8| ((u16::from(c) * a + 127) / 255) as u8;
                dst[i] = pm(src[i]);
                dst[i + 1] = pm(src[i + 1]);
                dst[i + 2] = pm(src[i + 2]);
                dst[i + 3] = a as u8;
            }
        }
        Ok(())
    }

    /// The bookmarks: depth, title and page. At most 2000, whatever the file claims.
    pub fn contents(&self) -> Vec<(u8, String, usize)> {
        const MOST: usize = 2000;
        const DEEPEST: u8 = 8;
        let mut out = Vec::new();
        // What is left to visit, the next one last.
        let mut left: Vec<(u8, PdfBookmark)> = self
            .document
            .bookmarks()
            .root()
            .map(|b| (0, b))
            .into_iter()
            .collect();
        // Counts what it visits, not what it finds: broken bookmarks can go round in circles.
        for _ in 0..MOST {
            let Some((depth, bookmark)) = left.pop() else {
                break;
            };
            let page = bookmark
                .destination()
                .and_then(|d| d.page_index().ok())
                .or_else(|| match bookmark.action()? {
                    PdfAction::LocalDestination(a) => a.destination().ok()?.page_index().ok(),
                    _ => None,
                });
            if let (Some(title), Some(page)) = (bookmark.title(), page)
                && !title.trim().is_empty()
            {
                out.push((depth, title.trim().to_owned(), page as usize));
            }
            left.extend(bookmark.next_sibling().map(|b| (depth, b)));
            if depth < DEEPEST {
                left.extend(bookmark.first_child().map(|b| (depth + 1, b)));
            }
        }
        out
    }

    /// The page's characters in reading order.
    pub fn page_chars(&self, index: usize) -> Result<Vec<PageChar>, Error> {
        // More than any page a person reads; each costs several calls.
        const MOST: usize = 50_000;
        /// PDFium gives places in whole pixels.
        const FINE: f64 = 16.0;
        let &(w, h) = self
            .sizes
            .get(index)
            .ok_or_else(|| Error::Invalid(format!("no page {index}")))?;
        let page = self.document.pages().get(index as PdfPageIndex)?;
        let config = PdfRenderConfig::new().set_target_size((w * FINE) as i32, (h * FINE) as i32);
        let place = |x: PdfPoints, y: PdfPoints| -> Result<Point, Error> {
            let (x, y) = page.points_to_pixels(x, y, &config)?;
            Ok(Point::new(f64::from(x) / FINE, f64::from(y) / FINE))
        };
        let text = page.text()?;
        let mut out = Vec::new();
        for c in text.chars().iter().take(MOST) {
            let Some(value) = c.unicode_char() else {
                continue;
            };
            let bounds = c.loose_bounds().ok().filter(|_| !value.is_control());
            let rect = match bounds {
                Some(b) => {
                    Rect::from_points(place(b.left(), b.top())?, place(b.right(), b.bottom())?)
                }
                None => Rect::ZERO,
            };
            out.push(PageChar { c: value, rect });
        }
        Ok(out)
    }

    pub fn page_text(&self, index: usize) -> Result<String, Error> {
        let page = self.document.pages().get(index as PdfPageIndex)?;
        Ok(page.text()?.all())
    }
}

pub struct PdfPainter(pub Rc<PdfFile>);

impl SheetPainter for PdfPainter {
    fn paint(&self, index: usize, sheet: Rect, pixmap: &mut Pixmap, vp: &Viewport) {
        if index >= self.0.page_count() {
            return;
        }
        let origin = (
            (sheet.x0 - vp.origin.x) * vp.scale,
            (sheet.y0 - vp.origin.y) * vp.scale,
        );
        // A page that fails to render stays blank.
        let _ = self.0.render_into(index, pixmap, origin, vp.scale);
    }

    fn chars(&self, index: usize) -> Vec<PageChar> {
        self.0.page_chars(index).unwrap_or_default()
    }

    fn contents(&self) -> Vec<(u8, String, usize)> {
        self.0.contents()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lopdf::{Document, Object, dictionary};

    /// Three pages; bookmarks "One" (with "Inside" below it) and "Two", then an untitled one that
    /// leads back to itself through a second.
    fn with_bookmarks() -> Vec<u8> {
        let mut doc =
            Document::load_mem(&crate::testpdf::make_pdf(&[(300.0, 400.0, 0); 3])).unwrap();
        let pages: Vec<_> = doc.get_pages().into_values().collect();
        let [root, one, inside, two, a, b] = std::array::from_fn(|_| doc.new_object_id());
        let to = |page: usize| Object::Array(vec![pages[page].into(), "Fit".into()]);
        for (id, entry) in [
            (
                root,
                dictionary! { "First" => one, "Last" => b, "Count" => 5 },
            ),
            (
                one,
                dictionary! {
                    "Title" => Object::string_literal("One"), "Parent" => root, "Dest" => to(0),
                    "First" => inside, "Last" => inside, "Count" => 1, "Next" => two,
                },
            ),
            (
                inside,
                dictionary! {
                    "Title" => Object::string_literal("Inside"), "Parent" => one, "Dest" => to(1),
                },
            ),
            (
                two,
                dictionary! {
                    "Title" => Object::string_literal("Two"), "Parent" => root, "Dest" => to(2),
                    "Next" => a,
                },
            ),
            (a, dictionary! { "Parent" => root, "Next" => b }),
            (b, dictionary! { "Parent" => root, "Next" => a }),
        ] {
            doc.objects.insert(id, Object::Dictionary(entry));
        }
        doc.catalog_mut().unwrap().set("Outlines", root);
        let mut out = Vec::new();
        doc.save_to(&mut out).unwrap();
        out
    }

    #[test]
    fn characters_are_where_the_page_shows_them() {
        if crate::engine().is_err() {
            return;
        }
        // The text starts 100 points from the left and 70 from the top, before the page is turned.
        let pdf = crate::testpdf::make_pdf(&[(300.0, 400.0, 0), (300.0, 400.0, 90)]);
        let file = PdfFile::open(pdf).unwrap();
        let chars = file.page_chars(0).unwrap();
        let text: String = chars.iter().map(|c| c.c).collect();
        assert_eq!(text.trim(), "Lecture 3");
        let first = chars[0].rect;
        assert!(
            (first.x0 - 100.0 * UNITS_PER_POINT).abs() < 3.0,
            "{first:?}"
        );
        assert!(first.contains(Point::new(first.center().x, 66.0 * UNITS_PER_POINT)));
        let turned = file.page_chars(1).unwrap()[0].rect;
        assert!(
            (turned.y0 - 100.0 * UNITS_PER_POINT).abs() < 3.0,
            "{turned:?}"
        );
        let x = (400.0 - 66.0) * UNITS_PER_POINT;
        assert!(
            turned.contains(Point::new(x, turned.center().y)),
            "{turned:?}"
        );
    }

    #[test]
    fn contents_lists_the_bookmarks() {
        if crate::engine().is_err() {
            return;
        }
        let file = PdfFile::open(with_bookmarks()).unwrap();
        let expected = [(0, "One", 0), (1, "Inside", 1), (0, "Two", 2)];
        let found = file.contents();
        let found: Vec<_> = found.iter().map(|(d, t, p)| (*d, t.as_str(), *p)).collect();
        assert_eq!(found, expected);
    }
}
