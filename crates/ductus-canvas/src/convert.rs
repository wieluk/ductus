use crate::{Canvas, TileLayer};
use ductus_core::{Command, Item, MathBox, Stroke, StrokeId, TextBox, Tool};

impl Canvas {
    /// The selected pen strokes; highlights stay as they are.
    pub fn selected_ink(&self) -> Vec<Stroke> {
        self.selected_strokes()
            .filter(|s| s.style.tool == Tool::Pen)
            .cloned()
            .collect()
    }

    /// Replaces the selected ink with recognized text, or with a LaTeX formula, as one undo step.
    /// With `only`, just those strokes go: the lines that were read, not drawings in between.
    /// Gives the new box's id and its bottom-right corner (document units), for opening it to edit.
    pub fn replace_ink(
        &mut self,
        content: &str,
        math: bool,
        only: &[StrokeId],
    ) -> Option<(StrokeId, kurbo::Point)> {
        let mut ink = self.selected_ink();
        if !only.is_empty() {
            ink.retain(|s| only.contains(&s.id));
        }
        let bounds = crate::union(ink.iter().map(ductus_ink::bounds))?;
        if content.trim().is_empty() {
            return None;
        }
        let ids = ink.iter().map(|s| s.id).collect();
        let id = self.doc.alloc_id();
        let added: Item = if math {
            let at_one = crate::math::measured(MathBox {
                id,
                source: ductus_math::strip_delimiters(content).to_owned(),
                syntax: "latex".into(),
                x: bounds.x0,
                y: bounds.y0,
                width: 0.0,
                height: 0.0,
                angle: 0.0,
                scale: 1.0,
                color: self.pen.color,
            });
            // About as tall as the handwriting it replaces.
            let scale = if at_one.height > 0.0 {
                (bounds.height() / at_one.height).clamp(0.8, 4.0)
            } else {
                1.5
            };
            crate::math::measured(MathBox { scale, ..at_one }).into()
        } else {
            let lines = content.lines().count().max(1) as f64;
            TextBox {
                id,
                markdown: content.to_owned(),
                x: bounds.x0,
                y: bounds.y0,
                width: bounds.width().max(160.0),
                height: lines * TextBox::FONT_SIZE * 1.5,
                angle: 0.0,
                scale: 1.0,
            }
            .into()
        };
        let placed = ductus_ink::item_rect(added.as_ref());
        let removed = Command::remove(&self.doc, &ids)?;
        let cmd = Command::Batch(vec![removed, Command::add(added)]);
        self.clear_selection();
        self.tiles
            .invalidate(TileLayer::Base, bounds.inflate(8.0, 8.0));
        self.commit(cmd);
        Some((id, kurbo::Point::new(placed.x1, placed.y1)))
    }
}
