use crate::{Canvas, TileLayer};
use ductus_core::{
    Command, Document, Image, Item, ItemRef, MathBox, Stroke, StrokeId, TextBox, Tool,
};
use std::collections::HashMap;

/// Whether two items are the same but for their ids and sizes, which follow from the contents.
fn same(a: ItemRef, b: ItemRef) -> bool {
    match (a, b) {
        (ItemRef::Stroke(a), ItemRef::Stroke(b)) => a.style == b.style && a.points == b.points,
        (ItemRef::Image(a), ItemRef::Image(b)) => {
            Image {
                id: b.id,
                ..a.clone()
            } == *b
        }
        (ItemRef::Text(a), ItemRef::Text(b)) => {
            (a.x, a.y, a.scale, a.angle) == (b.x, b.y, b.scale, b.angle) && a.markdown == b.markdown
        }
        (ItemRef::Math(a), ItemRef::Math(b)) => {
            (a.x, a.y, a.scale, a.angle, a.color) == (b.x, b.y, b.scale, b.angle, b.color)
                && (&a.source, &a.syntax) == (&b.source, &b.syntax)
        }
        _ => false,
    }
}

/// Where an item starts, to look it up by.
fn corner(item: ItemRef) -> (u64, u64) {
    let (x, y) = match item {
        ItemRef::Stroke(s) => s.points.first().map_or((0.0, 0.0), |p| (p.x, p.y)),
        _ => item
            .placement()
            .map_or((0.0, 0.0), |((x, y, ..), _)| (x, y)),
    };
    (x.to_bits(), y.to_bits())
}

impl Canvas {
    /// Adds what another version of this page has and it lacks, as one undo step; gives how many
    /// items that were. A box that was changed in both is added a little beside the one here.
    pub fn combine(&mut self, other: &Document) -> usize {
        /// How far a second version of a box is moved, in document units.
        const BESIDE: f64 = 24.0;
        let mut here: HashMap<(u64, u64), Vec<ItemRef>> = HashMap::new();
        for item in self.doc.items() {
            here.entry(corner(item)).or_default().push(item);
        }
        let mut missing = Vec::new();
        for item in other.items() {
            let near = here.get(&corner(item)).map_or(&[][..], Vec::as_slice);
            if near.iter().any(|&n| same(n, item)) {
                continue;
            }
            let covered = near.iter().any(|n| !matches!(n, ItemRef::Stroke(_)));
            let step = match item {
                ItemRef::Stroke(_) => 0.0,
                _ if covered => BESIDE,
                _ => 0.0,
            };
            let moment = other.moment(item.id());
            missing.push((item.to_item().moved(step, step), moment));
        }
        if missing.is_empty() {
            return 0;
        }
        let items: Vec<Item> = missing
            .into_iter()
            .map(|(item, moment)| {
                let id = self.doc.alloc_id();
                self.doc.set_moment(id, moment);
                item.with_id(id)
            })
            .collect();
        for item in &items {
            self.tiles
                .invalidate(TileLayer::Base, ductus_ink::item_rect(item.as_ref()));
        }
        let added = items.len();
        self.commit(Command::Add(items));
        added
    }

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
