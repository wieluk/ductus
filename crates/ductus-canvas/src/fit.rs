//! Fitting the page to the window; a fit stays until the user zooms by hand.

use crate::{Canvas, View};
use kurbo::{Rect, Vec2};

/// Room left around a fitted page, in screen pixels.
const MARGIN: f64 = 16.0;
/// A few words on an endless page aren't blown up to fill the window.
const MAX_FIT_INK: f64 = 1.5;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Fit {
    #[default]
    None,
    Width,
    Page,
}

/// What a fit shows, and which document y stays at the top of the window.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Target {
    sheet: Option<usize>,
    area: Rect,
    top: f64,
}

impl Canvas {
    pub fn fit(&self) -> Fit {
        self.fit
    }

    pub fn set_fit(&mut self, fit: Fit) {
        self.fit = fit;
        if let Some(target) = self.fit_target() {
            self.fit_to(target);
            self.settle();
        }
    }

    /// The sheet that was asked for until the view moves on, then the one in the middle of the
    /// window, or the nearest one.
    pub fn sheet_in_view(&self) -> Option<usize> {
        let sheets = self.layout.sheet_rects().len();
        if let Some((sheet, zoom, offset)) = self.asked_sheet
            && (zoom, offset) == (self.view.zoom, self.view.offset)
            && sheet < sheets
        {
            return Some(sheet);
        }
        self.sheet_near(self.view.visible_doc_rect().center().y)
    }

    pub(crate) fn sheet_near(&self, y: f64) -> Option<usize> {
        let sheets = self.layout.sheet_rects();
        let distance = |&i: &usize| (sheets[i].y0 - y).max(y - sheets[i].y1).max(0.0);
        (0..sheets.len()).min_by(|a, b| distance(a).total_cmp(&distance(b)))
    }

    pub(crate) fn fit_target(&self) -> Option<Target> {
        if self.fit == Fit::None {
            return None;
        }
        let sheet = self.sheet_in_view();
        let area = match sheet {
            Some(index) => self.layout.sheet_rects()[index],
            // An endless page is as wide as what is on it.
            None => crate::union(self.stack().entries.iter().map(|e| e.rect))
                .filter(|r| r.width() > 0.0 && r.height() > 0.0)?,
        };
        Some(Target {
            sheet,
            area,
            top: self.view.visible_doc_rect().y0,
        })
    }

    pub(crate) fn fit_to(&mut self, Target { sheet, area, top }: Target) {
        let View { width, height, .. } = self.view;
        if width <= 0.0 || height <= 0.0 {
            return;
        }
        let room = |length: f64| (length - 2.0 * MARGIN).max(1.0);
        let mut zoom = room(width) / area.width();
        if self.fit == Fit::Page {
            zoom = zoom.min(room(height) / area.height());
        }
        if !self.layout.is_paper() {
            zoom = zoom.min(MAX_FIT_INK);
        }
        let zoom = zoom.clamp(crate::MIN_ZOOM, crate::MAX_ZOOM);
        let x = width / 2.0 - area.center().x * zoom;
        let y = if self.fit == Fit::Page {
            height / 2.0 - area.center().y * zoom
        } else {
            // Reading on where the window was, but not above the page.
            -top.max(area.y0 - MARGIN / zoom) * zoom
        };
        self.view.zoom = zoom;
        self.view.offset = Vec2::new(x.round(), y.round());
        self.stay_on_sheet(sheet);
    }

    pub(crate) fn stay_on_sheet(&mut self, sheet: Option<usize>) {
        self.asked_sheet = sheet.map(|s| (s, self.view.zoom, self.view.offset));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ductus_core::{Document, Orientation, PageKind, PageSettings, PaperSize};
    use kurbo::Point;

    fn paper() -> Canvas {
        let mut c = Canvas::new();
        c.set_viewport(800.0, 600.0, 1.0);
        let settings = PageSettings {
            kind: PageKind::Paper {
                size: PaperSize::A4,
                orientation: Orientation::Portrait,
            },
            ..PageSettings::default()
        };
        c.load_document(Document::with_contents(settings, []));
        c
    }

    #[test]
    fn a_fit_follows_the_window_until_the_user_zooms() {
        let mut c = paper();
        let sheet = c.layout().sheet_rects()[0];
        c.set_fit(Fit::Width);
        let width = |c: &Canvas| c.view().to_screen_rect(sheet);
        assert!((width(&c).width() - 768.0).abs() < 1.0);
        c.pan_by(0.0, -500.0);
        let top = c.view().visible_doc_rect().y0;
        c.set_viewport(500.0, 600.0, 1.0);
        assert!((width(&c).width() - 468.0).abs() < 1.0);
        assert!(
            (c.view().visible_doc_rect().y0 - top).abs() < 2.0,
            "reads on"
        );
        c.zoom_around(Point::new(100.0, 100.0), 1.0);
        c.set_viewport(900.0, 600.0, 1.0);
        assert_eq!(c.view().zoom, 1.0);
        assert_eq!(c.fit(), Fit::None);
    }

    #[test]
    fn the_whole_page_fits_and_stays_the_same_sheet() {
        let mut c = paper();
        c.focus_sheet(1);
        c.set_fit(Fit::Page);
        let sheet = c.layout().sheet_rects()[1];
        for (w, h) in [(800.0, 600.0), (300.0, 900.0)] {
            c.set_viewport(w, h, 1.0);
            let shown = c.view().to_screen_rect(sheet);
            assert!(shown.x0 >= 15.0 && shown.x1 <= w - 15.0, "{shown:?}");
            assert!(shown.y0 >= 15.0 && shown.y1 <= h - 15.0, "{shown:?}");
        }
    }

    #[test]
    fn a_short_page_between_tall_ones_is_not_skipped() {
        let mut c = Canvas::new();
        c.set_viewport(1280.0, 800.0, 1.0);
        let settings = PageSettings {
            kind: PageKind::Pdf,
            ..PageSettings::default()
        };
        let mut doc = Document::with_contents(settings, []);
        doc.set_pdf_sheets(vec![(600.0, 1600.0), (600.0, 150.0), (600.0, 1600.0)]);
        c.load_document(doc);
        for fit in [Fit::None, Fit::Width, Fit::Page] {
            c.set_fit(fit);
            for sheet in [0, 1, 2, 1, 0] {
                c.focus_sheet(sheet);
                assert_eq!(c.sheet_in_view(), Some(sheet), "{fit:?}");
                let shown = c.view().visible_doc_rect();
                let rect = c.layout().sheet_rects()[sheet];
                assert!(shown.y0 <= rect.y0 && shown.y1 > rect.y0, "{fit:?}");
            }
        }
        c.focus_sheet(1);
        c.set_viewport(1000.0, 700.0, 1.0);
        assert_eq!(c.sheet_in_view(), Some(1), "after a resize");
        c.pan_by(0.0, -900.0);
        assert_eq!(c.sheet_in_view(), Some(2), "after scrolling on");
    }

    #[test]
    fn an_empty_endless_page_keeps_its_size() {
        let mut c = Canvas::new();
        c.set_viewport(800.0, 600.0, 1.0);
        c.set_fit(Fit::Width);
        assert_eq!(c.view().zoom, 1.0);
    }
}
