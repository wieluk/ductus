//! Following the links of the PDF on the page, and coming back.

use crate::Canvas;
use crate::focus::ABOVE;
use ductus_render::{LinkTarget, PageLink};
use kurbo::{Point, Vec2};
use std::rc::Rc;

/// Ways back kept.
const MOST: usize = 50;

impl Canvas {
    fn sheet_links(&self, sheet: usize) -> Rc<Vec<PageLink>> {
        if let Some(links) = self.sheet_links.borrow().get(&sheet) {
            return links.clone();
        }
        let links = self.painter.as_deref().map(|p| p.links(sheet));
        let links = Rc::new(links.unwrap_or_default());
        self.sheet_links.borrow_mut().insert(sheet, links.clone());
        links
    }

    /// Where the PDF's link at a place on the screen leads.
    pub fn pdf_link_at(&self, screen: Point) -> Option<LinkTarget> {
        let p = self.view.to_doc(screen);
        let sheet = self.layout.sheets.iter().position(|s| s.contains(p))?;
        let p = p - self.layout.sheets[sheet].origin().to_vec2();
        // The one on top was added last.
        let links = self.sheet_links(sheet);
        let link = links.iter().rev().find(|l| l.rect.contains(p))?;
        Some(link.target.clone())
    }

    /// Scrolls to where a link in the PDF leads; `at` as the PDF counts.
    pub fn follow_pdf_link(&mut self, sheet: usize, at: Option<(f64, f64)>) {
        let Some(rect) = self.layout.sheets.get(sheet).copied() else {
            return;
        };
        self.remember_view();
        self.focus_sheet(sheet);
        let place = at.and_then(|at| self.painter.as_deref()?.place(sheet, at));
        if let Some(place) = place.filter(|p| p.y > 0.0 && p.y < rect.height()) {
            self.view.offset.y = (ABOVE - (rect.y0 + place.y) * self.view.zoom).round();
        }
    }

    /// The view as it is becomes the one `go_back` returns to.
    pub fn remember_view(&mut self) {
        if self.views_before.len() == MOST {
            self.views_before.remove(0);
        }
        self.views_before.push((self.view.zoom, self.view.offset));
    }

    /// The sheet `go_back` would show, if there is a way back.
    pub fn sheet_before(&self) -> Option<usize> {
        let &(zoom, offset) = self.views_before.last()?;
        let middle = (self.view.height / 2.0 - offset.y) / zoom;
        self.sheet_near(middle)
    }

    pub fn go_back(&mut self) {
        if let Some((zoom, offset)) = self.views_before.pop() {
            self.set_view(zoom, offset);
        }
    }

    /// Stays here for good.
    pub fn forget_views(&mut self) {
        self.views_before.clear();
    }
}

pub(crate) type Views = Vec<(f64, Vec2)>;

#[cfg(test)]
mod tests {
    use super::*;
    use ductus_core::{Document, PageKind, PageSettings};
    use ductus_render::{SheetPainter, Viewport};
    use kurbo::Rect;

    /// The first sheet has a link to the middle of the third and one to a website.
    struct Linked;

    impl SheetPainter for Linked {
        fn paint(&self, _: usize, _: Rect, _: &mut tiny_skia::Pixmap, _: &Viewport) {}

        fn links(&self, index: usize) -> Vec<PageLink> {
            let link = |y: f64, target| PageLink {
                rect: Rect::new(10.0, y, 100.0, y + 20.0),
                target,
            };
            let there = LinkTarget::Sheet {
                sheet: 2,
                at: Some((0.0, 400.0)),
            };
            match index {
                0 => vec![
                    link(10.0, there),
                    link(50.0, LinkTarget::Web("https://example.org".into())),
                ],
                _ => Vec::new(),
            }
        }

        fn place(&self, _: usize, (x, y): (f64, f64)) -> Option<Point> {
            Some(Point::new(x, 800.0 - y))
        }
    }

    #[test]
    fn links_lead_to_their_place_and_back() {
        let settings = PageSettings {
            kind: PageKind::Pdf,
            ..PageSettings::default()
        };
        let mut doc = Document::with_contents(settings, []);
        doc.set_pdf_sheets(vec![(600.0, 800.0); 3]);
        let mut c = Canvas::new();
        c.set_viewport(700.0, 500.0, 1.0);
        c.set_sheet_painter(Some(Box::new(Linked)));
        c.load_document(doc);
        let first = c.layout.sheets[0].origin().to_vec2();
        let on = |c: &Canvas, x: f64, y: f64| c.view.to_screen(Point::new(x, y) + first);
        assert_eq!(c.pdf_link_at(on(&c, 300.0, 300.0)), None);
        let web = c.pdf_link_at(on(&c, 20.0, 60.0));
        assert_eq!(web, Some(LinkTarget::Web("https://example.org".into())));
        let Some(LinkTarget::Sheet { sheet, at }) = c.pdf_link_at(on(&c, 20.0, 20.0)) else {
            panic!("a link");
        };
        let before = c.view.offset;
        assert_eq!(c.sheet_before(), None);
        c.follow_pdf_link(sheet, at);
        let target = c.layout.sheets[2].y0 + 400.0;
        let shown = c.view.to_screen(Point::new(0.0, target)).y;
        assert!((shown - ABOVE).abs() <= 1.0, "{shown}");
        assert_eq!(c.sheet_before(), Some(0));
        c.go_back();
        assert_eq!((c.view.offset, c.sheet_before()), (before, None));
    }
}
