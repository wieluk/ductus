//! The frontend lays out and draws text (it owns the fonts); the canvas keeps boxes, undo and selection.

use crate::Canvas;
use crate::selection::transformed;
use ductus_core::{Command, Item, ItemRef, StrokeId, TextBox};
use ductus_ink::{growth_shift, item_box};
use kurbo::{Point, Rect};
use std::borrow::Cow;
use std::collections::HashSet;

#[derive(Debug, Clone, PartialEq)]
pub struct TextView {
    pub id: StrokeId,
    pub markdown: String,
    /// Before its turn, of clockwise degrees about its centre.
    pub screen: Rect,
    pub angle: f64,
    pub scale: f64,
    pub selected: bool,
    /// Where the box lies among the canvas bands: band n is at 2n, boxes between.
    pub z: f64,
}

/// Its first line stays where it is, however it is turned.
fn with_height(text: &TextBox, height: f64) -> TextBox {
    let shift = growth_shift(text.angle, 0.0, height - text.height);
    TextBox {
        x: text.x + shift.x,
        y: text.y + shift.y,
        height,
        ..text.clone()
    }
}

impl Canvas {
    pub fn text_at(&self, at: Point) -> Option<StrokeId> {
        self.topmost(|i| matches!(i, ItemRef::Text(_)) && self.box_covers(i, at))
    }

    pub fn add_text(
        &mut self,
        x: f64,
        y: f64,
        width: f64,
        height: f64,
        markdown: &str,
    ) -> Option<StrokeId> {
        if markdown.trim().is_empty() {
            return None;
        }
        let text = TextBox {
            id: self.doc.alloc_id(),
            markdown: markdown.to_owned(),
            x,
            y,
            width,
            height,
            angle: 0.0,
            scale: 1.0,
        };
        let id = text.id;
        self.doc.set_moment(id, self.typing_since.take());
        self.commit(Command::add(text));
        Some(id)
    }

    pub fn set_text(&mut self, id: StrokeId, markdown: &str, height: f64) -> bool {
        let Some(before) = self.doc.text(id).cloned() else {
            return false;
        };
        let cmd = if markdown.trim().is_empty() {
            self.selection.remove(&id);
            Command::remove(&self.doc, &HashSet::from([id]))
        } else if before.markdown == markdown && (before.height - height).abs() < 0.01 {
            None
        } else {
            let after = TextBox {
                markdown: markdown.to_owned(),
                ..with_height(&before, height)
            };
            Some(Command::Replace {
                before: vec![before.into()],
                after: vec![after.into()],
            })
        };
        let Some(cmd) = cmd else {
            return false;
        };
        self.commit(cmd);
        self.redraw_overlay();
        true
    }

    /// No undo step either way: undoing goes back to texts rewritten alike.
    pub fn rewrite_texts(&mut self, rewrite: &dyn Fn(&str) -> Option<String>) -> bool {
        let changed = self.history.rewrite_texts(&mut self.doc, rewrite);
        if changed {
            self.redraw_overlay();
        }
        changed
    }

    /// No undo step: fonts or window scaling changed the layout, not the text.
    pub fn set_text_height(&mut self, id: StrokeId, height: f64) {
        if let Some(text) = self.doc.text(id)
            && (text.height - height).abs() >= 0.5
        {
            let updated = with_height(text, height);
            self.doc.replace(&[updated.into()]);
            self.redraw_overlay();
        }
    }

    pub fn text_views(&self) -> Vec<TextView> {
        let dragging = self.transforming();
        let z = self.stack().text_z();
        self.doc
            .texts()
            .iter()
            .filter(|t| !self.is_later(t.id))
            .map(|t| {
                let selected = self.selection.contains(&t.id);
                let t = if dragging && selected {
                    let moved = transformed(ItemRef::Text(t), self.selection_transform);
                    let Item::Text(moved) = moved else {
                        unreachable!("a moved text box is one");
                    };
                    Cow::Owned(moved)
                } else {
                    Cow::Borrowed(t)
                };
                TextView {
                    id: t.id,
                    markdown: t.markdown.clone(),
                    screen: self.view.to_screen_rect(item_box(ItemRef::Text(&t)).0),
                    angle: t.angle,
                    scale: self.view.zoom * t.scale,
                    selected: selected && self.spacing_line().is_none(),
                    z: z.get(&t.id).copied().unwrap_or(1.0),
                }
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use crate::Canvas;
    use kurbo::Point;

    fn canvas() -> Canvas {
        let mut c = Canvas::new();
        c.set_viewport(400.0, 300.0, 1.0);
        c
    }

    #[test]
    fn adding_editing_and_emptying_are_undoable() {
        let mut c = canvas();
        assert!(c.add_text(10.0, 20.0, 200.0, 21.0, "  ").is_none());
        let id = c.add_text(10.0, 20.0, 200.0, 21.0, "Limits").unwrap();
        assert_eq!(c.text_at(Point::new(50.0, 30.0)), Some(id));
        assert!(!c.set_text(id, "Limits", 21.0), "no change, no undo step");
        assert!(c.set_text(id, "**Limits**\n\nof sequences", 63.0));
        assert_eq!(c.document().texts()[0].height, 63.0);
        assert!(c.set_text(id, "", 0.0));
        assert!(c.document().texts().is_empty());
        c.undo();
        assert_eq!(
            c.document().texts()[0].markdown,
            "**Limits**\n\nof sequences"
        );
        c.undo();
        c.undo();
        assert!(c.document().texts().is_empty());
    }

    #[test]
    fn rewritten_texts_stay_rewritten_through_undo() {
        let mut c = canvas();
        let id = c.add_text(10.0, 10.0, 100.0, 20.0, "old").unwrap();
        c.set_text(id, "old and more", 20.0);
        let revision = c.revision();
        let rewrite = |t: &str| t.contains("old").then(|| t.replace("old", "new"));
        assert!(c.rewrite_texts(&rewrite));
        assert!(!c.rewrite_texts(&rewrite));
        assert_ne!(c.revision(), revision);
        assert_eq!(c.document().texts()[0].markdown, "new and more");
        c.undo();
        assert_eq!(c.document().texts()[0].markdown, "new");
        c.undo();
        c.redo();
        assert_eq!(c.document().texts()[0].markdown, "new");
    }
}
