//! Marked places on a page. Sheets are marked as a whole, one mark each; an endless page
//! anywhere.

use crate::Canvas;
use ductus_core::{Bookmark, Command, SheetRect, sheet_at};
use kurbo::Vec2;

/// How far a place on an endless page ends up below the top of the view.
const ABOVE: f64 = 24.0;

impl Canvas {
    fn sheet_list(&self) -> Vec<SheetRect> {
        let sheets = self.layout().sheet_rects().iter();
        sheets
            .map(|r| (r.x0, r.y0, r.width(), r.height()))
            .collect()
    }

    /// In page order, each with the sheet it is on.
    pub fn bookmarks(&self) -> Vec<(&Bookmark, Option<usize>)> {
        let sheets = self.sheet_list();
        self.document()
            .bookmarks()
            .iter()
            .map(|b| (b, sheet_at(&sheets, b.y)))
            .collect()
    }

    /// Marks a sheet (the one in view without `sheet`) or takes its mark away. An endless page is
    /// marked where it is scrolled to. Returns the new bookmark's index.
    pub fn toggle_bookmark(&mut self, sheet: Option<usize>) -> Option<usize> {
        let (x, y) = match sheet.or_else(|| self.sheet_in_view()) {
            Some(index) => {
                if let Some(at) = self.bookmarks().iter().position(|b| b.1 == Some(index)) {
                    self.remove_bookmark(at);
                    return None;
                }
                let sheet = self.layout().sheet_rects().get(index)?;
                (sheet.x0, sheet.y0)
            }
            None => {
                let view = self.view.visible_doc_rect();
                let above = ABOVE / self.view.zoom;
                let (x, y) = (view.center().x, view.y0 + above);
                let marks = self.document().bookmarks();
                if let Some(at) = marks.iter().position(|b| (b.y - y).abs() < above) {
                    self.remove_bookmark(at);
                    return None;
                }
                (x, y)
            }
        };
        let mut all = self.document().bookmarks().to_vec();
        let at = all.partition_point(|b| b.y <= y);
        all.insert(
            at,
            Bookmark {
                x,
                y,
                title: String::new(),
            },
        );
        self.change_bookmarks(all);
        Some(at)
    }

    pub fn rename_bookmark(&mut self, index: usize, title: &str) {
        let mut all = self.document().bookmarks().to_vec();
        if let Some(bookmark) = all.get_mut(index) {
            bookmark.title = title.trim().to_owned();
            self.change_bookmarks(all);
        }
    }

    pub fn remove_bookmark(&mut self, index: usize) {
        let mut all = self.document().bookmarks().to_vec();
        if index < all.len() {
            all.remove(index);
            self.change_bookmarks(all);
        }
    }

    fn change_bookmarks(&mut self, bookmarks: Vec<Bookmark>) {
        if let Some(cmd) = Command::set_bookmarks(&self.doc, bookmarks) {
            self.history.apply(&mut self.doc, cmd);
        }
    }

    pub fn focus_bookmark(&mut self, index: usize) {
        let Some((bookmark, sheet)) = self.bookmarks().get(index).copied() else {
            return;
        };
        let (x, y) = (bookmark.x, bookmark.y);
        if let Some(sheet) = sheet {
            self.focus_sheet(sheet);
            return;
        }
        let z = self.view.zoom;
        self.view.offset = Vec2::new(
            (self.view.width / 2.0 - x * z).round(),
            (ABOVE - y * z).round(),
        );
        if let Some(target) = self.fit_target() {
            self.fit_to(target);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ductus_core::{Document, PageKind, PageSettings};

    #[test]
    fn a_sheet_has_one_bookmark() {
        let mut doc = Document::with_contents(
            PageSettings {
                kind: PageKind::Pdf,
                ..PageSettings::default()
            },
            [],
        );
        doc.set_pdf_sheets(vec![(300.0, 400.0); 3]);
        let mut c = Canvas::new();
        c.set_viewport(400.0, 300.0, 1.0);
        c.load_document(doc);
        c.focus_sheet(1);
        assert_eq!(c.toggle_bookmark(None), Some(0));
        assert_eq!(c.toggle_bookmark(Some(0)), Some(0));
        c.rename_bookmark(1, " Proof ");
        let found: Vec<_> = c
            .bookmarks()
            .iter()
            .map(|(b, sheet)| (b.title.clone(), *sheet))
            .collect();
        assert_eq!(found, [("".into(), Some(0)), ("Proof".into(), Some(1))]);
        c.focus_bookmark(0);
        assert_eq!(c.sheet_in_view(), Some(0));
        assert_eq!(c.toggle_bookmark(Some(1)), None);
        assert_eq!(c.bookmarks().len(), 1);
        c.undo();
        assert_eq!(c.bookmarks()[1].0.title, "Proof");
    }

    #[test]
    fn an_endless_page_is_marked_where_it_is_scrolled_to() {
        let mut c = Canvas::new();
        c.set_viewport(400.0, 300.0, 1.0);
        c.view.offset = Vec2::new(-1000.0, -2000.0);
        assert_eq!(c.toggle_bookmark(None), Some(0));
        c.view.offset = Vec2::ZERO;
        c.focus_bookmark(0);
        assert_eq!(c.view.offset, Vec2::new(-1000.0, -2000.0));
        // There it is again, so this takes it away.
        assert_eq!(c.toggle_bookmark(None), None);
        assert!(c.bookmarks().is_empty());
    }
}
