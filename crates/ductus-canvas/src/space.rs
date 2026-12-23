//! The space tool: a drag down makes room at the pen, a drag up closes empty room.

use crate::stack::Kind;
use crate::{Canvas, Gesture, TileLayer};
use kurbo::{Point, Rect};

impl Canvas {
    /// Takes everything below the pen; on paper and PDFs only what is on that sheet, which it
    /// doesn't leave.
    pub(crate) fn begin_spacing(&mut self, at: Point) -> Gesture {
        let sheet = self
            .layout
            .sheet_rects()
            .iter()
            .copied()
            .find(|s| at.y >= s.y0 && at.y < s.y1);
        let on_sheet =
            |y: f64| sheet.is_none_or(|s| y >= s.y0 && y < s.y1) || !self.layout.is_paper();
        let (mut below, mut above) = (Vec::new(), f64::NEG_INFINITY);
        let mut taken: Option<Rect> = None;
        for e in &self.stack().entries {
            // A line of writing reaches a little above and below where one would put the pen.
            let y = match e.kind {
                Kind::Stroke => e.rect.center().y,
                _ => e.rect.y0,
            };
            // Turned, a thing may reach over the edge of its sheet.
            if !on_sheet(e.rect.center().y) {
                continue;
            }
            if y >= at.y {
                below.push(e.id);
                taken = crate::union(taken.into_iter().chain([e.rect]));
            } else {
                above = above.max(e.rect.y1);
            }
        }
        if sheet.is_none() && self.layout.is_paper() {
            // Between two sheets there is nothing to push.
            (below, taken) = (Vec::new(), None);
        }
        let reach = match taken {
            None => (0.0, 0.0),
            Some(r) => {
                let top = sheet.map_or(f64::NEG_INFINITY, |s| s.y0).max(above);
                let up = if top.is_finite() {
                    top - r.y0
                } else {
                    at.y.min(r.y0) - r.y0
                };
                (
                    up.min(0.0),
                    sheet.map_or(f64::INFINITY, |s| (s.y1 - r.y1).max(0.0)),
                )
            }
        };
        if let Some(r) = taken {
            self.tiles.invalidate(TileLayer::Base, r);
        }
        self.selection = below.into_iter().collect();
        Gesture::Spacing {
            line: at.y,
            start: at,
            reach,
        }
    }

    /// The line everything below is taken from, across the window.
    pub(crate) fn spacing_line(&self) -> Option<Rect> {
        let Some(Gesture::Spacing { line, .. }) = self.gesture else {
            return None;
        };
        let view = self.view.visible_doc_rect();
        Some(Rect::new(view.x0, line, view.x1, line))
    }
}

#[cfg(test)]
mod tests {
    use crate::tests::{canvas_for_tests, drag};
    use crate::{Canvas, ToolMode};
    use kurbo::Point;

    fn tops(c: &Canvas) -> Vec<f64> {
        c.document().texts().iter().map(|t| t.y).collect()
    }

    fn page() -> Canvas {
        let mut c = canvas_for_tests();
        c.add_text(20.0, 20.0, 100.0, 20.0, "above").unwrap();
        c.add_text(20.0, 100.0, 100.0, 20.0, "below").unwrap();
        c.set_tool(ToolMode::Space);
        c
    }

    #[test]
    fn dragging_down_makes_room_in_one_undo_step() {
        let mut c = page();
        let from = c.view().to_screen(Point::new(200.0, 60.0));
        drag(&mut c, (from.x, from.y), (from.x + 30.0, from.y + 50.0));
        assert_eq!(tops(&c), [20.0, 150.0]);
        assert_eq!(c.selection_count(), 0, "nothing stays selected");
        c.undo();
        assert_eq!(tops(&c), [20.0, 100.0]);
    }

    #[test]
    fn dragging_up_stops_at_what_is_above() {
        let mut c = page();
        let from = c.view().to_screen(Point::new(200.0, 60.0));
        drag(&mut c, (from.x, from.y), (from.x, from.y - 500.0));
        assert_eq!(tops(&c), [20.0, 40.0]);
        c.undo();
        c.pointer_down(
            crate::Device::Pen,
            crate::Sample::at(from.x, from.y, 0),
            None,
        );
        c.pointer_move(&[crate::Sample::at(from.x, from.y + 40.0, 10)]);
        c.pointer_cancel();
        assert_eq!(tops(&c), [20.0, 100.0]);
        assert_eq!(c.selection_count(), 0);
    }
}
