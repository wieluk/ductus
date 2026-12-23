//! Selecting the text of the PDF on the page: to copy, highlight or search for it.

use crate::Canvas;
use ductus_core::{Command, InkPoint, LinePattern, Rgba, Stroke, StrokeStyle, Tool};
use ductus_render::PageChar;
use kurbo::{BezPath, Point, Rect, Shape};
use std::rc::Rc;

const SELECTION_COLOR: Rgba = Rgba {
    r: 0.25,
    g: 0.47,
    b: 0.95,
    a: 0.3,
};
/// How far from any text a press still selects, in pixels on the screen.
const REACH: f64 = 24.0;

/// Between two characters: how many come before it on its sheet.
type Place = (usize, usize);

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct TextSelection {
    anchor: Place,
    head: Place,
}

impl TextSelection {
    fn ends(&self) -> (Place, Place) {
        (self.anchor.min(self.head), self.anchor.max(self.head))
    }
}

fn drawn(c: &PageChar) -> bool {
    c.rect.width() > 0.0 && c.rect.height() > 0.0
}

/// PDFium's marks for a hyphen that only breaks a word over two lines.
fn soft_hyphen(c: char) -> bool {
    matches!(c, '\u{2}' | '\u{ad}' | '\u{fffe}')
}

impl Canvas {
    fn sheet_text(&self, sheet: usize) -> Rc<Vec<PageChar>> {
        if let Some(chars) = self.sheet_texts.borrow().get(&sheet) {
            return chars.clone();
        }
        let chars = self.painter.as_deref().map(|p| p.chars(sheet));
        let chars = Rc::new(chars.unwrap_or_default());
        self.sheet_texts.borrow_mut().insert(sheet, chars.clone());
        chars
    }

    /// The character nearest to a place on the screen, its distance, and the place beside it.
    fn nearest_char(&self, screen: Point) -> Option<(usize, usize, f64, Place)> {
        let p = self.view.to_doc(screen);
        let sheets = self.layout().sheet_rects();
        let below = |r: &Rect| (r.y0 - p.y).max(p.y - r.y1).max(0.0);
        let sheet =
            (0..sheets.len()).min_by(|&a, &b| below(&sheets[a]).total_cmp(&below(&sheets[b])))?;
        let chars = self.sheet_text(sheet);
        let p = p - sheets[sheet].origin().to_vec2();
        let gap = |r: &Rect| {
            let dx = (r.x0 - p.x).max(p.x - r.x1).max(0.0);
            let dy = (r.y0 - p.y).max(p.y - r.y1).max(0.0);
            (dx, dy)
        };
        // Beside a line is nearer to it than the lines above and below.
        let distance = |r: &Rect| gap(r).0.hypot(gap(r).1 * 4.0);
        let (index, c) = chars
            .iter()
            .enumerate()
            .filter(|(_, c)| drawn(c))
            .min_by(|a, b| distance(&a.1.rect).total_cmp(&distance(&b.1.rect)))?;
        let after = usize::from(p.x > c.rect.center().x);
        let away = gap(&c.rect).0.hypot(gap(&c.rect).1) * self.view.zoom;
        Some((sheet, index, away, (sheet, index + after)))
    }

    /// Starts selecting at a place on the screen; false away from any text.
    pub fn begin_text_selection(&mut self, screen: Point) -> bool {
        self.clear_text_selection();
        let Some((_, _, _, place)) = self.nearest_char(screen).filter(|n| n.2 <= REACH) else {
            return false;
        };
        self.text_selection = Some(TextSelection {
            anchor: place,
            head: place,
        });
        true
    }

    pub fn extend_text_selection(&mut self, screen: Point) {
        let head = self.nearest_char(screen).map(|n| n.3);
        if let (Some(selection), Some(head)) = (&mut self.text_selection, head)
            && selection.head != head
        {
            selection.head = head;
            self.redraw_overlay();
        }
    }

    /// Takes hold of one end again, to move it with `extend_text_selection`.
    pub fn grab_text_selection(&mut self, first: bool) {
        if let Some(selection) = &mut self.text_selection {
            let (from, to) = selection.ends();
            (selection.anchor, selection.head) = if first { (to, from) } else { (from, to) };
        }
    }

    /// Selects the word at a place on the screen; false away from any.
    pub fn select_word(&mut self, screen: Point) -> bool {
        self.clear_text_selection();
        let Some((sheet, index, _, _)) = self.nearest_char(screen).filter(|n| n.2 <= REACH) else {
            return false;
        };
        let chars = self.sheet_text(sheet);
        let in_word = |i: &usize| chars[*i].c.is_alphanumeric() || soft_hyphen(chars[*i].c);
        let (mut from, mut to) = (index, index + 1);
        if in_word(&index) {
            from = (0..index).rev().take_while(in_word).last().unwrap_or(index);
            to = (index..chars.len())
                .take_while(in_word)
                .last()
                .unwrap_or(index)
                + 1;
        }
        self.text_selection = Some(TextSelection {
            anchor: (sheet, from),
            head: (sheet, to),
        });
        self.redraw_overlay();
        true
    }

    /// All the text of the sheet in view.
    pub fn select_sheet_text(&mut self) {
        let Some(sheet) = self.sheet_in_view() else {
            return;
        };
        let count = self.sheet_text(sheet).len();
        self.text_selection = (count > 0).then_some(TextSelection {
            anchor: (sheet, 0),
            head: (sheet, count),
        });
        self.redraw_overlay();
    }

    pub fn clear_text_selection(&mut self) {
        if self.text_selection.take().is_some() {
            self.redraw_overlay();
        }
    }

    /// The selected characters of each sheet.
    fn selected_chars(&self) -> Vec<(usize, Vec<PageChar>)> {
        let Some(selection) = &self.text_selection else {
            return Vec::new();
        };
        let (from, to) = selection.ends();
        (from.0..=to.0)
            .map(|sheet| {
                let chars = self.sheet_text(sheet);
                let end = if sheet == to.0 { to.1 } else { chars.len() };
                let start = if sheet == from.0 { from.1 } else { 0 };
                (sheet, chars.get(start..end).unwrap_or_default().to_vec())
            })
            .collect()
    }

    pub fn selected_text(&self) -> String {
        let mut out = String::new();
        for (_, chars) in self.selected_chars() {
            if !out.is_empty() && !out.ends_with('\n') {
                out.push('\n');
            }
            let mut joined = false;
            for c in chars.iter().map(|c| c.c) {
                match c {
                    '\r' => {}
                    '\n' if joined => joined = false,
                    c if soft_hyphen(c) => joined = true,
                    c => {
                        joined = false;
                        out.push(c);
                    }
                }
            }
        }
        out.trim().to_owned()
    }

    /// The selected lines, in document coordinates.
    pub(crate) fn text_selection_lines(&self) -> Vec<Rect> {
        let sheets = self.layout().sheet_rects();
        let mut out = Vec::new();
        for (sheet, chars) in self.selected_chars() {
            let Some(origin) = sheets.get(sheet).map(|s| s.origin().to_vec2()) else {
                continue;
            };
            let mut line: Option<Rect> = None;
            for c in chars.iter().filter(|c| drawn(c)) {
                line = match line {
                    Some(l) if same_line(l, c.rect) => Some(l.union(c.rect)),
                    done => {
                        out.extend(done.map(|l| l + origin));
                        Some(c.rect)
                    }
                };
            }
            out.extend(line.map(|l| l + origin));
        }
        out
    }

    /// The selection's first and last line on the screen, for its handles.
    pub fn text_selection_ends(&self) -> Option<(Rect, Rect)> {
        let lines = self.text_selection_lines();
        let (first, last) = (lines.first()?, lines.last()?);
        Some((
            self.view.to_screen_rect(*first),
            self.view.to_screen_rect(*last),
        ))
    }

    /// A stroke of the highlighter over each selected line.
    pub fn highlight_selected_text(&mut self, color: Rgba) {
        // As see-through as the highlighter's ink.
        let color = Rgba {
            a: self.highlighter.color.a,
            ..color
        };
        let strokes: Vec<Stroke> = self
            .text_selection_lines()
            .into_iter()
            .map(|line| {
                // Its ends are round and reach past its points.
                let inset = (line.height() * 0.35).min(line.width() / 2.0);
                let point = |x: f64| InkPoint {
                    x,
                    y: line.center().y,
                    pressure: 0.5,
                    tilt_x: 0.0,
                    tilt_y: 0.0,
                    t: 0,
                };
                Stroke {
                    id: self.doc.alloc_id(),
                    style: StrokeStyle {
                        tool: Tool::Highlighter,
                        color,
                        width: line.height(),
                        pattern: LinePattern::Solid,
                    },
                    points: vec![point(line.x0 + inset), point(line.x1 - inset)],
                }
            })
            .collect();
        self.clear_text_selection();
        if !strokes.is_empty() {
            self.history.apply(&mut self.doc, Command::AddMany(strokes));
            self.tiles.invalidate_layer(crate::TileLayer::Base);
            self.sync_layout();
        }
    }

    pub(crate) fn render_text_selection(
        &self,
        pixmap: &mut tiny_skia::Pixmap,
        vp: &ductus_render::Viewport,
    ) {
        let mut path = BezPath::new();
        for line in self.text_selection_lines() {
            path.extend(line.path_elements(0.1));
        }
        if let Some(fill) = ductus_render::StrokePath::fill(&path, SELECTION_COLOR) {
            ductus_render::render_strokes(pixmap, vp, std::iter::once(&fill), None);
        }
    }
}

/// Whether a character goes on with the line: beside its end, at the same height.
fn same_line(line: Rect, next: Rect) -> bool {
    let shared = line.y1.min(next.y1) - line.y0.max(next.y0);
    let height = line.height().min(next.height());
    shared > height * 0.5
        && next.x0 > line.x0 - height
        && next.x0 - line.x1 < line.height().max(next.height()) * 3.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use ductus_core::{Document, PageKind, PageSettings};
    use ductus_render::{SheetPainter, Viewport};
    use tiny_skia::Pixmap;

    /// Every sheet reads "One two" and, below it, "three"; each letter is 10 wide and 20 high.
    struct Letters;

    impl SheetPainter for Letters {
        fn paint(&self, _: usize, _: Rect, _: &mut Pixmap, _: &Viewport) {}

        fn chars(&self, _: usize) -> Vec<PageChar> {
            let mut out = Vec::new();
            for (row, text) in ["One two\r\n", "three\u{2}\r\nfold"].iter().enumerate() {
                for (i, c) in text.chars().enumerate() {
                    let at = Point::new(50.0 + 10.0 * i as f64, 50.0 + 30.0 * row as f64);
                    let size = if c.is_control() { 0.0 } else { 1.0 };
                    let rect = Rect::from_origin_size(at, (10.0 * size, 20.0 * size));
                    out.push(PageChar { c, rect });
                }
            }
            out
        }
    }

    fn canvas() -> Canvas {
        let settings = PageSettings {
            kind: PageKind::Pdf,
            ..PageSettings::default()
        };
        let mut doc = Document::with_contents(settings, []);
        doc.set_pdf_sheets(vec![(300.0, 200.0); 2]);
        let mut c = Canvas::new();
        c.set_viewport(300.0, 424.0, 1.0);
        c.set_sheet_painter(Some(Box::new(Letters)));
        c.load_document(doc);
        c.set_view(1.0, kurbo::Vec2::ZERO);
        c
    }

    #[test]
    fn dragging_selects_from_letter_to_letter() {
        let mut c = canvas();
        assert!(!c.begin_text_selection(Point::new(250.0, 180.0)));
        assert!(c.begin_text_selection(Point::new(52.0, 60.0)));
        assert_eq!(c.selected_text(), "");
        c.extend_text_selection(Point::new(79.0, 60.0));
        assert_eq!(c.selected_text(), "One");
        // Far right of the second line: up to its end.
        c.extend_text_selection(Point::new(290.0, 90.0));
        assert_eq!(c.selected_text(), "One two\nthreefold");
        assert_eq!(c.text_selection_lines().len(), 2);
        // The first end moves on its own.
        c.grab_text_selection(true);
        c.extend_text_selection(Point::new(91.0, 60.0));
        assert_eq!(c.selected_text(), "two\nthreefold");
        // Onto the next sheet.
        c.grab_text_selection(false);
        c.extend_text_selection(Point::new(79.0, 284.0));
        assert_eq!(c.selected_text(), "two\nthreefold\nOne");
    }

    #[test]
    fn a_word_is_selected_and_highlighted() {
        let mut c = canvas();
        assert!(c.select_word(Point::new(105.0, 60.0)));
        assert_eq!(c.selected_text(), "two");
        c.highlight_selected_text(Rgba::rgb(1.0, 0.9, 0.1));
        assert_eq!(c.selected_text(), "");
        let stroke = &c.document().strokes()[0];
        assert_eq!(stroke.style.tool, Tool::Highlighter);
        assert_eq!(stroke.style.width, 20.0);
        assert!(stroke.style.color.a < 0.5, "the text stays readable");
        assert_eq!(stroke.points[0].y, 60.0);
        c.undo();
        assert!(c.document().strokes().is_empty());
        c.select_sheet_text();
        assert_eq!(c.selected_text(), "One two\nthreefold");
    }
}
