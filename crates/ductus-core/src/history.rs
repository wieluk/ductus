use crate::{Bookmark, Document, Item, PageSettings, Stroke, StrokeId};
use std::collections::HashSet;

#[derive(Debug, Clone)]
pub enum Command {
    SetSettings {
        old: PageSettings,
        new: PageSettings,
    },
    /// New items, bottom first.
    Add(Vec<Item>),
    /// With their former indices, ascending, so undo restores the order.
    Remove(Vec<(usize, Item)>),
    Replace {
        before: Vec<Item>,
        after: Vec<Item>,
    },
    /// No pieces means the whole stroke was erased.
    Split {
        index: usize,
        original: Stroke,
        pieces: Vec<Stroke>,
    },
    /// Items moved up or down the stack: their stacking keys before and after.
    Restack {
        before: Vec<(StrokeId, i64)>,
        after: Vec<(StrokeId, i64)>,
    },
    SetBookmarks {
        before: Vec<Bookmark>,
        after: Vec<Bookmark>,
    },
    Batch(Vec<Command>),
}

fn add(doc: &mut Document, items: &[Item]) {
    for item in items {
        doc.insert(usize::MAX, item.clone());
    }
}

fn remove<'a>(doc: &mut Document, items: impl IntoIterator<Item = &'a Item>) {
    doc.remove(&items.into_iter().map(Item::id).collect());
}

impl Command {
    pub fn set_settings(doc: &Document, new: PageSettings) -> Option<Command> {
        let old = *doc.settings();
        (old != new).then_some(Command::SetSettings { old, new })
    }

    pub fn set_bookmarks(doc: &Document, after: Vec<Bookmark>) -> Option<Command> {
        let before = doc.bookmarks().to_vec();
        (before != after).then_some(Command::SetBookmarks { before, after })
    }

    pub fn split(doc: &Document, id: StrokeId, pieces: Vec<Stroke>) -> Option<Command> {
        let index = doc.strokes().iter().position(|s| s.id == id)?;
        Some(Command::Split {
            index,
            original: doc.strokes()[index].clone(),
            pieces,
        })
    }

    pub fn add(item: impl Into<Item>) -> Command {
        Command::Add(vec![item.into()])
    }

    /// None if none of them are on the page.
    pub fn remove(doc: &Document, ids: &HashSet<StrokeId>) -> Option<Command> {
        let mut last = None;
        let mut index = 0;
        let mut items = Vec::new();
        for item in doc.unordered() {
            // Each kind counts from the start.
            let kind = Some(std::mem::discriminant(&item));
            index = if kind == last { index + 1 } else { 0 };
            last = kind;
            if ids.contains(&item.id()) {
                items.push((index, item.to_item()));
            }
        }
        (!items.is_empty()).then_some(Command::Remove(items))
    }

    /// Stacks the page's items in this order, bottom first.
    pub fn restack(doc: &Document, order: &[StrokeId]) -> Option<Command> {
        let (before, after): (Vec<_>, Vec<_>) = order
            .iter()
            .enumerate()
            .map(|(z, id)| ((*id, doc.z(*id)), (*id, z as i64)))
            .filter(|(b, a)| b != a)
            .unzip();
        (!after.is_empty()).then_some(Command::Restack { before, after })
    }

    fn rewrite_texts(&mut self, rewrite: &dyn Fn(&str) -> Option<String>) {
        let items: Vec<&mut Item> = match self {
            Command::Add(items) => items.iter_mut().collect(),
            Command::Remove(items) => items.iter_mut().map(|(_, i)| i).collect(),
            Command::Replace { before, after } => before.iter_mut().chain(after).collect(),
            Command::Batch(commands) => {
                for cmd in commands {
                    cmd.rewrite_texts(rewrite);
                }
                return;
            }
            _ => return,
        };
        for item in items {
            if let Item::Text(text) = item {
                text.rewrite(rewrite);
            }
        }
    }

    pub fn apply(&self, doc: &mut Document) {
        match self {
            Command::SetSettings { new, .. } => doc.set_settings(*new),
            Command::Add(items) => add(doc, items),
            Command::Remove(items) => remove(doc, items.iter().map(|(_, i)| i)),
            Command::Replace { after, .. } => doc.replace(after),
            Command::Split {
                index,
                original,
                pieces,
            } => {
                doc.remove(&HashSet::from([original.id]));
                doc.stack_like(pieces.iter().map(|p| p.id), original.id);
                doc.time_like(pieces, original);
                for (k, piece) in pieces.iter().enumerate() {
                    doc.insert(index + k, piece.clone().into());
                }
            }
            Command::Restack { after, .. } => doc.set_z(after),
            Command::SetBookmarks { after, .. } => doc.set_bookmarks(after.clone()),
            Command::Batch(commands) => commands.iter().for_each(|c| c.apply(doc)),
        }
    }

    pub fn revert(&self, doc: &mut Document) {
        match self {
            Command::SetSettings { old, .. } => doc.set_settings(*old),
            Command::Add(items) => remove(doc, items),
            Command::Remove(items) => {
                // Ascending order restores every item to its original index.
                for (index, item) in items {
                    doc.insert(*index, item.clone());
                }
            }
            Command::Replace { before, .. } => doc.replace(before),
            Command::Split {
                index,
                original,
                pieces,
            } => {
                doc.remove(&pieces.iter().map(|p| p.id).collect());
                doc.insert(*index, original.clone().into());
            }
            Command::Restack { before, .. } => doc.set_z(before),
            Command::SetBookmarks { before, .. } => doc.set_bookmarks(before.clone()),
            Command::Batch(commands) => commands.iter().rev().for_each(|c| c.revert(doc)),
        }
    }
}

/// Steps that can be undone, per page.
pub const MAX_UNDO: usize = 1000;

#[derive(Debug, Default)]
pub struct History {
    undo: Vec<Command>,
    redo: Vec<Command>,
    /// Tells callers whether the page changed since it was saved.
    revision: u64,
    /// New steps only: unlike the revision, undoing and redoing leave it.
    recorded: u64,
}

impl History {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn apply(&mut self, doc: &mut Document, cmd: Command) {
        cmd.apply(doc);
        self.record(cmd);
    }

    /// For commands the caller has already applied.
    pub fn record(&mut self, cmd: Command) {
        self.undo.push(cmd);
        // Each step keeps copies of what it changed: a long session keeps only the newest ones.
        if self.undo.len() > MAX_UNDO {
            self.undo.drain(..self.undo.len() - MAX_UNDO);
        }
        self.redo.clear();
        self.revision += 1;
        self.recorded += 1;
    }

    pub fn undo(&mut self, doc: &mut Document) -> bool {
        let Some(cmd) = self.undo.pop() else {
            return false;
        };
        cmd.revert(doc);
        self.redo.push(cmd);
        self.revision += 1;
        true
    }

    pub fn redo(&mut self, doc: &mut Document) -> bool {
        let Some(cmd) = self.redo.pop() else {
            return false;
        };
        cmd.apply(doc);
        self.undo.push(cmd);
        self.revision += 1;
        true
    }

    /// Changes text on the page and in every step kept. True if the page's changed.
    pub fn rewrite_texts(
        &mut self,
        doc: &mut Document,
        rewrite: &dyn Fn(&str) -> Option<String>,
    ) -> bool {
        for cmd in self.undo.iter_mut().chain(&mut self.redo) {
            cmd.rewrite_texts(rewrite);
        }
        let changed = doc.rewrite_texts(rewrite);
        self.revision += u64::from(changed);
        changed
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn recorded(&self) -> u64 {
        self.recorded
    }

    /// Something was done outside this history that can be redone itself.
    pub fn forget_redo(&mut self) {
        self.redo.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{InkPoint, StrokeStyle};

    fn stroke(doc: &mut Document) -> Stroke {
        Stroke {
            id: doc.alloc_id(),
            style: StrokeStyle::default(),
            points: vec![InkPoint::at(0.0, 0.0)],
        }
    }

    fn ids(doc: &Document) -> Vec<u64> {
        doc.strokes().iter().map(|s| s.id.0).collect()
    }

    #[test]
    fn add_undo_redo() {
        let mut doc = Document::new();
        let mut h = History::new();
        let s = stroke(&mut doc);
        h.apply(&mut doc, Command::add(s));
        assert_eq!(ids(&doc), [1]);
        assert!(h.undo(&mut doc));
        assert!(doc.strokes().is_empty());
        assert!(h.redo(&mut doc));
        assert_eq!(ids(&doc), [1]);
        assert!(!h.redo(&mut doc));
    }

    #[test]
    fn remove_restores_original_order() {
        let mut doc = Document::new();
        let mut h = History::new();
        for _ in 0..5 {
            let s = stroke(&mut doc);
            h.apply(&mut doc, Command::add(s));
        }
        let cmd = Command::remove(&doc, &[4, 2, 99].map(StrokeId).into()).unwrap();
        h.apply(&mut doc, cmd);
        assert_eq!(ids(&doc), [1, 3, 5]);
        h.undo(&mut doc);
        assert_eq!(ids(&doc), [1, 2, 3, 4, 5]);
    }

    #[test]
    fn new_command_clears_redo() {
        let mut doc = Document::new();
        let mut h = History::new();
        let s = stroke(&mut doc);
        h.apply(&mut doc, Command::add(s));
        h.undo(&mut doc);
        let s = stroke(&mut doc);
        h.apply(&mut doc, Command::add(s));
        assert!(!h.can_redo());
        assert_eq!(h.revision(), 3);
    }

    #[test]
    fn batched_splits_undo_in_one_step() {
        let mut doc = Document::new();
        let mut h = History::new();
        for _ in 0..3 {
            let s = stroke(&mut doc);
            h.apply(&mut doc, Command::add(s));
        }
        let mut steps = Vec::new();
        let (a, b) = (stroke(&mut doc), stroke(&mut doc));
        let targets = [
            (StrokeId(2), vec![a.clone(), b]),
            (a.id, vec![]),
            (StrokeId(3), vec![]),
        ];
        for (id, pieces) in targets {
            let cmd = Command::split(&doc, id, pieces).unwrap();
            cmd.apply(&mut doc);
            steps.push(cmd);
        }
        assert_eq!(ids(&doc), [1, 5]);
        h.record(Command::Batch(steps));
        h.undo(&mut doc);
        assert_eq!(ids(&doc), [1, 2, 3]);
        h.redo(&mut doc);
        assert_eq!(ids(&doc), [1, 5]);
    }

    #[test]
    fn only_the_newest_steps_are_kept() {
        let mut doc = Document::new();
        let mut h = History::new();
        for _ in 0..MAX_UNDO + 5 {
            let s = stroke(&mut doc);
            h.apply(&mut doc, Command::add(s));
        }
        let mut undone = 0;
        while h.undo(&mut doc) {
            undone += 1;
        }
        assert_eq!(undone, MAX_UNDO);
        assert_eq!(doc.strokes().len(), 5, "the oldest strokes stay");
    }
}
