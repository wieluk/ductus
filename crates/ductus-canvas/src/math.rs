use crate::selection::corners;
use crate::{Canvas, TileLayer};
use ductus_core::{Command, Item, ItemRef, MathBox, Rgba, StrokeId};
use ductus_ink::{growth_shift, item_box, item_rect};
use ductus_render::{StrokePath, Viewport};
use kurbo::{Point, Rect};
use std::collections::HashSet;
use tiny_skia::Pixmap;

const NEW_FORMULA_SCALE: f64 = 1.5;

#[derive(Debug, Clone)]
pub(crate) struct MathDraft {
    target: Option<StrokeId>,
    math: MathBox,
}

fn math_rect(math: &MathBox) -> Rect {
    item_rect(ItemRef::Math(math))
}

/// Grown to the right and down until it can be grabbed.
fn at_least(r: Rect, size: f64) -> Rect {
    Rect::new(r.x0, r.y0, r.x1.max(r.x0 + size), r.y1.max(r.y0 + size))
}

/// A formula with mistakes keeps its previous size.
pub(crate) fn measured(mut math: MathBox) -> MathBox {
    if let Some((w, h)) = ductus_math::size(&math) {
        let shift = growth_shift(math.angle, w - math.width, h - math.height);
        (math.x, math.y) = (math.x + shift.x, math.y + shift.y);
        (math.width, math.height) = (w, h);
    }
    math
}

pub(crate) fn math_paths(math: &MathBox) -> Vec<StrokePath> {
    ductus_math::outlines(math)
        .iter()
        .filter_map(|(path, color)| StrokePath::fill(path, *color))
        .collect()
}

impl Canvas {
    pub fn math_at(&self, at: Point) -> Option<StrokeId> {
        self.topmost(|i| matches!(i, ItemRef::Math(_)) && self.box_covers(i, at))
    }

    pub fn begin_math(&mut self, at: Point, syntax: &str, color: Rgba) {
        self.cancel_math();
        self.clear_selection();
        self.begin_typing();
        self.math_draft = Some(MathDraft {
            target: None,
            math: MathBox {
                id: StrokeId(0),
                source: String::new(),
                syntax: syntax.to_owned(),
                x: at.x,
                y: at.y,
                width: 0.0,
                height: 0.0,
                angle: 0.0,
                // A bit larger than body text, to sit well with handwriting.
                scale: NEW_FORMULA_SCALE,
                color,
            },
        });
    }

    pub fn edit_math(&mut self, id: StrokeId) -> Option<(String, String)> {
        self.cancel_math();
        let math = self.doc.math(id)?.clone();
        self.clear_selection();
        self.tiles.invalidate(TileLayer::Base, math_rect(&math));
        let found = (math.source.clone(), math.syntax.clone());
        self.math_draft = Some(MathDraft {
            target: Some(id),
            math,
        });
        self.redraw_overlay();
        Some(found)
    }

    pub fn set_math_draft(&mut self, source: &str, syntax: &str) -> String {
        let Some(draft) = &mut self.math_draft else {
            return String::new();
        };
        draft.math.source = source.to_owned();
        draft.math.syntax = syntax.to_owned();
        let problem = if source.trim().is_empty() {
            String::new()
        } else {
            match ductus_math::layout(&draft.math).as_ref() {
                Ok(_) => String::new(),
                Err(e) => e.clone(),
            }
        };
        draft.math = measured(draft.math.clone());
        self.redraw_overlay();
        problem
    }

    pub fn commit_math(&mut self) -> bool {
        let Some(draft) = self.math_draft.take() else {
            return false;
        };
        self.redraw_overlay();
        let math = measured(draft.math);
        let empty = math.source.trim().is_empty();
        let cmd = match draft.target {
            Some(id) => {
                let before = self.doc.math(id).expect("target exists").clone();
                self.tiles.invalidate(TileLayer::Base, math_rect(&before));
                if empty {
                    Command::remove(&self.doc, &HashSet::from([id]))
                } else if before == math {
                    None
                } else {
                    Some(Command::Replace {
                        before: vec![before.into()],
                        after: vec![math.clone().into()],
                    })
                }
            }
            None if empty => None,
            None => {
                let id = self.doc.alloc_id();
                self.doc.set_moment(id, self.typing_since.take());
                Some(Command::add(MathBox { id, ..math.clone() }))
            }
        };
        self.tiles.invalidate(TileLayer::Base, math_rect(&math));
        let Some(cmd) = cmd else {
            return false;
        };
        self.commit(cmd);
        true
    }

    pub fn cancel_math(&mut self) {
        if let Some(draft) = self.math_draft.take() {
            if let Some(id) = draft.target
                && let Some(math) = self.doc.math(id)
            {
                self.tiles.invalidate(TileLayer::Base, math_rect(math));
            }
            self.redraw_overlay();
        }
    }

    pub fn math_draft_screen_rect(&self) -> Option<Rect> {
        let math = &self.math_draft.as_ref()?.math;
        Some(self.view.to_screen_rect(at_least(math_rect(math), 24.0)))
    }

    pub(crate) fn math_draft_target(&self) -> Option<StrokeId> {
        self.math_draft.as_ref().and_then(|d| d.target)
    }

    pub(crate) fn math_draft_bounds(&self) -> Option<Rect> {
        let math = &self.math_draft.as_ref()?.math;
        Some(math_rect(math).inflate(8.0, 8.0))
    }

    pub(crate) fn render_math_draft(&self, pixmap: &mut Pixmap, vp: &Viewport) {
        if let Some(draft) = &self.math_draft {
            let paths = math_paths(&draft.math);
            ductus_render::render_strokes(pixmap, vp, paths.iter(), None);
            let (r, turn) = item_box(ItemRef::Math(&draft.math));
            let frame = corners(at_least(r.inflate(4.0, 4.0), 24.0)).map(|c| turn * c);
            ductus_render::render_guide(pixmap, vp, &frame, true, crate::SELECTION_COLOR);
        }
    }

    pub(crate) fn render_math(
        &self,
        id: StrokeId,
        pixmap: &mut Pixmap,
        vp: &Viewport,
        clip: Option<&tiny_skia::Mask>,
    ) {
        if let Some(math) = self.doc.math(id) {
            let paths = math_paths(math);
            ductus_render::render_strokes(pixmap, vp, paths.iter(), clip);
        }
    }

    /// Another Typst or font version may lay formulas out a little differently.
    pub(crate) fn measure_maths(&mut self) {
        let maths = self.doc.maths().iter();
        let changed: Vec<Item> = maths
            .filter_map(|math| {
                let updated = measured(math.clone());
                (updated != *math).then(|| updated.into())
            })
            .collect();
        if !changed.is_empty() {
            self.doc.replace(&changed);
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::tests::canvas_for_tests as canvas;
    use ductus_core::Rgba;
    use kurbo::Point;

    #[test]
    fn editing_changes_and_emptying_removes() {
        let mut c = canvas();
        let at = c.view.to_doc(Point::new(100.0, 100.0));
        c.begin_math(at, "typst", Rgba::BLACK);
        c.set_math_draft("x^2", "typst");
        c.commit_math();
        let id = c.document().maths()[0].id;
        assert_eq!(c.math_at(at + kurbo::Vec2::new(4.0, 4.0)), Some(id));
        assert_eq!(c.edit_math(id), Some(("x^2".into(), "typst".into())));
        c.set_math_draft("x^3", "typst");
        assert!(c.commit_math());
        assert_eq!(c.document().maths()[0].source, "x^3");
        c.edit_math(id);
        c.set_math_draft("", "typst");
        c.commit_math();
        assert!(c.document().maths().is_empty());
        c.undo();
        assert_eq!(c.document().maths()[0].source, "x^3");
        c.edit_math(id);
        c.set_math_draft("y", "typst");
        c.cancel_math();
        assert_eq!(c.document().maths()[0].source, "x^3");
    }
}
