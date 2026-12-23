use crate::{
    Image, MathBox, PageKind, PageSettings, SHEET_GAP, SheetEdit, SheetRect, Stroke, StrokeId,
    TextBox, sheet_at, stack_sheets,
};
use std::collections::HashMap;

/// Largest coordinate or size a file may hold; anything beyond is dropped when a page is read.
pub const MAX_COORD: f64 = 1e6;
pub const MAX_POINTS: usize = 100_000;
const MAX_SHEETS: usize = 10_000;
const MAX_BOOKMARKS: usize = 10_000;

fn sane(v: f64) -> bool {
    v.is_finite() && v.abs() <= MAX_COORD
}

fn sane_size(v: f64) -> bool {
    sane(v) && v >= 0.0
}

fn sane_scale(scale: f64) -> f64 {
    if scale.is_finite() {
        scale.clamp(0.01, 100.0)
    } else {
        1.0
    }
}

/// Anything on a page, owned.
#[derive(Debug, Clone, PartialEq)]
pub enum Item {
    Stroke(Stroke),
    Image(Image),
    Text(TextBox),
    Math(MathBox),
}

/// Anything on a page.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ItemRef<'a> {
    Stroke(&'a Stroke),
    Image(&'a Image),
    Text(&'a TextBox),
    Math(&'a MathBox),
}

impl Item {
    /// Within bounds, or None if nothing drawable is left.
    fn sanitized(self) -> Option<Self> {
        let boxed =
            |x: f64, y: f64, w: f64, h: f64| sane(x) && sane(y) && sane_size(w) && sane_size(h);
        match self {
            Item::Stroke(mut s) => {
                s.points.retain(|p| sane(p.x) && sane(p.y));
                s.points.truncate(MAX_POINTS);
                s.style.width = if s.style.width.is_finite() {
                    s.style.width.clamp(0.1, 500.0)
                } else {
                    3.0
                };
                (!s.points.is_empty()).then_some(Item::Stroke(s))
            }
            Item::Image(i) => boxed(i.x, i.y, i.width, i.height).then_some(Item::Image(i)),
            Item::Text(mut t) => {
                t.scale = sane_scale(t.scale);
                boxed(t.x, t.y, t.width, t.height).then_some(Item::Text(t))
            }
            Item::Math(mut m) => {
                m.scale = sane_scale(m.scale);
                boxed(m.x, m.y, m.width, m.height).then_some(Item::Math(m))
            }
        }
    }
}

impl ItemRef<'_> {
    pub fn id(&self) -> StrokeId {
        match self {
            ItemRef::Stroke(s) => s.id,
            ItemRef::Image(i) => i.id,
            ItemRef::Text(t) => t.id,
            ItemRef::Math(m) => m.id,
        }
    }
}

/// A place on the page to come back to.
#[derive(Debug, Clone, PartialEq)]
pub struct Bookmark {
    pub x: f64,
    pub y: f64,
    /// Empty until it is named; it is then called after its page number.
    pub title: String,
}

/// How a sheet's contents move with it.
#[derive(Clone, Copy)]
struct SheetTurn {
    from: SheetRect,
    to: SheetRect,
    /// Clockwise quarter turns.
    turns: u8,
}

impl SheetTurn {
    fn point(&self, x: f64, y: f64) -> (f64, f64) {
        let (mut w, mut h) = (self.from.2, self.from.3);
        let (mut x, mut y) = (x - self.from.0, y - self.from.1);
        for _ in 0..self.turns {
            (x, y) = (h - y, x);
            (w, h) = (h, w);
        }
        (self.to.0 + x, self.to.1 + y)
    }

    /// The new corner of a box that isn't turned itself, kept on the sheet.
    fn upright(&self, (x, y, w, h): SheetRect) -> (f64, f64) {
        if self.turns == 0 {
            return self.point(x, y);
        }
        let (cx, cy) = self.point(x + w / 2.0, y + h / 2.0);
        let (left, top, width, height) = self.to;
        (
            (cx - w / 2.0).clamp(left, left + (width - w).max(0.0)),
            (cy - h / 2.0).clamp(top, top + (height - h).max(0.0)),
        )
    }
}

#[derive(Debug, Default, Clone)]
pub struct Document {
    strokes: Vec<Stroke>,
    images: Vec<Image>,
    texts: Vec<TextBox>,
    maths: Vec<MathBox>,
    next_id: u64,
    settings: PageSettings,
    pdf_sheets: Vec<(f64, f64)>,
    /// From the top of the page down.
    bookmarks: Vec<Bookmark>,
    /// One stacking order for every kind of item: higher lies on top, ties go by id.
    /// Removed items keep theirs, so undo puts them back where they were.
    z: HashMap<StrokeId, i64>,
    z_top: i64,
    /// Bumped by every change to the items, so views know when to look again.
    version: u64,
}

impl Document {
    pub fn new() -> Self {
        Self::default()
    }

    /// Ids are reassigned so they stay unique within the document.
    pub fn with_contents(
        settings: PageSettings,
        strokes: impl IntoIterator<Item = Stroke>,
    ) -> Self {
        Self::with_items(settings, strokes.into_iter().map(Item::Stroke))
    }

    /// Stacked in the given order, bottom first; ids are reassigned like `with_contents`.
    /// Pages come from other devices and apps, so items are kept within bounds.
    pub fn with_items(settings: PageSettings, items: impl IntoIterator<Item = Item>) -> Self {
        let mut doc = Self {
            settings: settings.sanitized(),
            ..Self::default()
        };
        doc.extend(items);
        doc
    }

    pub fn with_images(mut self, images: impl IntoIterator<Item = Image>) -> Self {
        self.extend(images.into_iter().map(Item::Image));
        self
    }

    pub fn with_texts(mut self, texts: impl IntoIterator<Item = TextBox>) -> Self {
        self.extend(texts.into_iter().map(Item::Text));
        self
    }

    pub fn with_maths(mut self, maths: impl IntoIterator<Item = MathBox>) -> Self {
        self.extend(maths.into_iter().map(Item::Math));
        self
    }

    fn extend(&mut self, items: impl IntoIterator<Item = Item>) {
        for item in items.into_iter().filter_map(Item::sanitized) {
            let id = self.alloc_id();
            self.stack_on_top(id);
            match item {
                Item::Stroke(mut s) => {
                    s.id = id;
                    self.strokes.push(s);
                }
                Item::Image(mut i) => {
                    i.id = id;
                    self.images.push(i);
                }
                Item::Text(mut t) => {
                    t.id = id;
                    self.texts.push(t);
                }
                Item::Math(mut m) => {
                    m.id = id;
                    self.maths.push(m);
                }
            }
        }
    }

    pub fn maths(&self) -> &[MathBox] {
        &self.maths
    }

    pub fn math_index_of(&self, id: StrokeId) -> Option<usize> {
        self.maths.iter().position(|m| m.id == id)
    }

    pub(crate) fn insert_math(&mut self, index: usize, math: MathBox) {
        self.next_id = self.next_id.max(math.id.0);
        self.stack_on_top(math.id);
        self.version += 1;
        self.maths.insert(index.min(self.maths.len()), math);
    }

    pub(crate) fn remove_math(&mut self, id: StrokeId) -> Option<(usize, MathBox)> {
        let index = self.math_index_of(id)?;
        self.version += 1;
        Some((index, self.maths.remove(index)))
    }

    pub(crate) fn replace_maths(&mut self, maths: &[MathBox]) {
        self.version += 1;
        for math in maths {
            if let Some(i) = self.math_index_of(math.id) {
                self.maths[i] = math.clone();
            }
        }
    }

    /// Outside the undo history: the size is derived from the source.
    pub fn update_math_quietly(&mut self, math: MathBox) {
        self.version += 1;
        if let Some(i) = self.math_index_of(math.id) {
            self.maths[i] = math;
        }
    }

    pub fn texts(&self) -> &[TextBox] {
        &self.texts
    }

    pub fn text_index_of(&self, id: StrokeId) -> Option<usize> {
        self.texts.iter().position(|t| t.id == id)
    }

    pub(crate) fn insert_text(&mut self, index: usize, text: TextBox) {
        self.next_id = self.next_id.max(text.id.0);
        self.stack_on_top(text.id);
        self.version += 1;
        self.texts.insert(index.min(self.texts.len()), text);
    }

    pub(crate) fn remove_text(&mut self, id: StrokeId) -> Option<(usize, TextBox)> {
        let index = self.text_index_of(id)?;
        self.version += 1;
        Some((index, self.texts.remove(index)))
    }

    /// Outside the undo history: the height is derived from the contents.
    pub fn update_text_quietly(&mut self, text: TextBox) {
        self.version += 1;
        if let Some(i) = self.text_index_of(text.id) {
            self.texts[i] = text;
        }
    }

    pub(crate) fn rewrite_texts(&mut self, rewrite: &dyn Fn(&str) -> Option<String>) -> bool {
        let mut changed = false;
        for text in &mut self.texts {
            if let Some(markdown) = rewrite(&text.markdown) {
                text.markdown = markdown;
                changed = true;
            }
        }
        self.version += u64::from(changed);
        changed
    }

    pub(crate) fn replace_texts(&mut self, texts: &[TextBox]) {
        self.version += 1;
        for text in texts {
            if let Some(i) = self.text_index_of(text.id) {
                self.texts[i] = text.clone();
            }
        }
    }

    pub fn strokes(&self) -> &[Stroke] {
        &self.strokes
    }

    pub fn images(&self) -> &[Image] {
        &self.images
    }

    pub fn settings(&self) -> &PageSettings {
        &self.settings
    }

    fn content_bottom(&self) -> f64 {
        self.strokes
            .iter()
            .flat_map(|s| s.points.iter().map(move |p| p.y + s.style.width / 2.0))
            .chain(self.images.iter().map(|i| i.y + i.height))
            .chain(self.texts.iter().map(|t| t.y + t.height))
            .chain(self.maths.iter().map(|m| m.y + m.height))
            .fold(0.0, f64::max)
    }

    pub fn sheets_used(&self) -> Option<usize> {
        let (_, h) = self.settings.kind.sheet_size()?;
        let pitch = h + SHEET_GAP;
        Some(((self.content_bottom() / pitch).floor() as usize + 1).min(MAX_SHEETS))
    }

    /// The PDF's sheets in a new order, each taking what is on it along; ids stay.
    /// What is on sheets left out is removed. Ink and pictures turn with their sheet, text stays
    /// upright. `turned` names the picture of an image after clockwise quarter turns.
    pub fn rearrange(&mut self, edits: &[SheetEdit], mut turned: impl FnMut(&Image, u8) -> String) {
        let old = stack_sheets(&self.pdf_sheets);
        let sizes: Vec<(f64, f64)> = edits
            .iter()
            .map(|e| {
                let (w, h) = self.pdf_sheets[e.from];
                if e.turns % 2 == 1 { (h, w) } else { (w, h) }
            })
            .collect();
        let new = stack_sheets(&sizes);
        let mut moves: Vec<Option<SheetTurn>> = vec![None; old.len()];
        for (edit, &to) in edits.iter().zip(&new).filter(|(e, _)| !e.blank) {
            moves[edit.from] = Some(SheetTurn {
                from: old[edit.from],
                to,
                turns: edit.turns % 4,
            });
        }
        let turn_at = |y: f64| moves[sheet_at(&old, y)?];

        self.version += 1;
        self.pdf_sheets = sizes;
        self.strokes.retain_mut(|stroke| {
            let Some(turn) = stroke.points.first().and_then(|p| turn_at(p.y)) else {
                return false;
            };
            for p in &mut stroke.points {
                (p.x, p.y) = turn.point(p.x, p.y);
                for _ in 0..turn.turns {
                    (p.tilt_x, p.tilt_y) = (-p.tilt_y, p.tilt_x);
                }
            }
            true
        });
        self.images.retain_mut(|image| {
            let Some(turn) = turn_at(image.y) else {
                return false;
            };
            if turn.turns > 0 {
                image.source = turned(image, turn.turns);
            }
            let (x, y) = turn.point(image.x + image.width / 2.0, image.y + image.height / 2.0);
            if turn.turns % 2 == 1 {
                std::mem::swap(&mut image.width, &mut image.height);
            }
            (image.x, image.y) = (x - image.width / 2.0, y - image.height / 2.0);
            true
        });
        self.texts.retain_mut(|t| {
            let to = turn_at(t.y).map(|turn| turn.upright((t.x, t.y, t.width, t.height)));
            (t.x, t.y) = to.unwrap_or((t.x, t.y));
            to.is_some()
        });
        self.maths.retain_mut(|m| {
            let to = turn_at(m.y).map(|turn| turn.upright((m.x, m.y, m.width, m.height)));
            (m.x, m.y) = to.unwrap_or((m.x, m.y));
            to.is_some()
        });
        let mut bookmarks = std::mem::take(&mut self.bookmarks);
        bookmarks.retain_mut(|b| {
            let to = turn_at(b.y).map(|turn| turn.upright((b.x, b.y, 0.0, 0.0)));
            (b.x, b.y) = to.unwrap_or((b.x, b.y));
            to.is_some()
        });
        self.set_bookmarks(bookmarks);
    }

    pub fn set_pdf_sheets(&mut self, mut sizes: Vec<(f64, f64)>) {
        sizes.truncate(MAX_SHEETS);
        sizes.retain(|&(w, h)| sane_size(w) && sane_size(h) && w > 0.0 && h > 0.0);
        self.pdf_sheets = sizes;
    }

    pub fn bookmarks(&self) -> &[Bookmark] {
        &self.bookmarks
    }

    pub fn set_bookmarks(&mut self, mut bookmarks: Vec<Bookmark>) {
        bookmarks.retain(|b| sane(b.x) && sane(b.y));
        bookmarks.truncate(MAX_BOOKMARKS);
        bookmarks.sort_by(|a, b| a.y.total_cmp(&b.y));
        self.bookmarks = bookmarks;
    }

    pub fn pdf_sheets(&self) -> &[(f64, f64)] {
        &self.pdf_sheets
    }

    pub fn sheets(&self, spare: usize) -> Vec<SheetRect> {
        match self.settings.kind {
            PageKind::Endless => Vec::new(),
            PageKind::Pdf => stack_sheets(&self.pdf_sheets),
            PageKind::Paper { .. } => {
                let size = self.settings.kind.sheet_size().expect("paper has a size");
                let count = self.sheets_used().unwrap_or(1) + spare;
                stack_sheets(&vec![size; count])
            }
        }
    }

    pub fn alloc_id(&mut self) -> StrokeId {
        self.next_id += 1;
        StrokeId(self.next_id)
    }

    pub fn index_of(&self, id: StrokeId) -> Option<usize> {
        self.strokes.iter().position(|s| s.id == id)
    }

    pub(crate) fn insert(&mut self, index: usize, stroke: Stroke) {
        self.next_id = self.next_id.max(stroke.id.0);
        self.stack_on_top(stroke.id);
        self.version += 1;
        self.strokes.insert(index.min(self.strokes.len()), stroke);
    }

    pub(crate) fn remove(&mut self, id: StrokeId) -> Option<(usize, Stroke)> {
        let index = self.index_of(id)?;
        self.version += 1;
        Some((index, self.strokes.remove(index)))
    }

    pub(crate) fn replace(&mut self, strokes: &[Stroke]) {
        self.version += 1;
        for stroke in strokes {
            if let Some(i) = self.index_of(stroke.id) {
                self.strokes[i] = stroke.clone();
            }
        }
    }

    pub fn image_index_of(&self, id: StrokeId) -> Option<usize> {
        self.images.iter().position(|i| i.id == id)
    }

    pub(crate) fn insert_image(&mut self, index: usize, image: Image) {
        self.next_id = self.next_id.max(image.id.0);
        self.stack_on_top(image.id);
        self.version += 1;
        self.images.insert(index.min(self.images.len()), image);
    }

    pub(crate) fn remove_image(&mut self, id: StrokeId) -> Option<(usize, Image)> {
        let index = self.image_index_of(id)?;
        self.version += 1;
        Some((index, self.images.remove(index)))
    }

    pub(crate) fn replace_images(&mut self, images: &[Image]) {
        self.version += 1;
        for image in images {
            if let Some(i) = self.image_index_of(image.id) {
                self.images[i] = image.clone();
            }
        }
    }

    fn stack_on_top(&mut self, id: StrokeId) {
        if !self.z.contains_key(&id) {
            self.z_top += 1;
            self.z.insert(id, self.z_top);
        }
    }

    /// Puts items that aren't on the page yet on top, in this order; adding them keeps it.
    pub fn stack_new_on_top(&mut self, ids: &[StrokeId]) {
        for id in ids {
            self.z.remove(id);
            self.stack_on_top(*id);
        }
    }

    /// New pieces of an item (cut by the eraser) stay where the item was.
    pub(crate) fn stack_like(&mut self, ids: impl IntoIterator<Item = StrokeId>, like: StrokeId) {
        let z = self.z(like);
        for id in ids {
            self.z.insert(id, z);
        }
    }

    pub(crate) fn set_z(&mut self, entries: &[(StrokeId, i64)]) {
        self.version += 1;
        for &(id, z) in entries {
            self.z_top = self.z_top.max(z);
            self.z.insert(id, z);
        }
    }

    pub fn z(&self, id: StrokeId) -> i64 {
        self.z.get(&id).copied().unwrap_or(0)
    }

    /// Orders items by where they lie: the greater key is on top.
    pub fn stack_key(&self, id: StrokeId) -> (i64, StrokeId) {
        (self.z(id), id)
    }

    /// Every item, bottom first.
    pub fn items(&self) -> Vec<ItemRef<'_>> {
        let mut items: Vec<ItemRef<'_>> = self
            .strokes
            .iter()
            .map(ItemRef::Stroke)
            .chain(self.images.iter().map(ItemRef::Image))
            .chain(self.texts.iter().map(ItemRef::Text))
            .chain(self.maths.iter().map(ItemRef::Math))
            .collect();
        items.sort_by_key(|i| self.stack_key(i.id()));
        items
    }

    pub fn version(&self) -> u64 {
        self.version
    }

    pub(crate) fn set_settings(&mut self, settings: PageSettings) {
        self.settings = settings;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::with_blank_after;
    use crate::{InkPoint, StrokeStyle};

    #[test]
    fn items_from_files_are_kept_within_bounds() {
        let point = |x: f64| InkPoint {
            x,
            y: 1.0,
            pressure: 1.0,
            tilt_x: 0.0,
            tilt_y: 0.0,
            t: 0,
        };
        let stroke = |xs: &[f64], width: f64| {
            Item::Stroke(Stroke {
                id: StrokeId(0),
                style: StrokeStyle {
                    width,
                    ..StrokeStyle::default()
                },
                points: xs.iter().map(|&x| point(x)).collect(),
            })
        };
        let mut settings = PageSettings::default();
        settings.background.spacing = 1e-9;
        let doc = Document::with_items(
            settings,
            [
                stroke(&[1.0, f64::NAN, 1e12], f64::INFINITY),
                stroke(&[1e12], 3.0),
                Item::Text(text_at(f64::INFINITY)),
                Item::Text(TextBox {
                    scale: 1e9,
                    ..text_at(5.0)
                }),
            ],
        );
        assert_eq!(doc.strokes().len(), 1);
        assert_eq!(doc.strokes()[0].points.len(), 1);
        assert_eq!(doc.strokes()[0].style.width, 3.0);
        assert_eq!(doc.texts().len(), 1);
        assert_eq!(doc.texts()[0].scale, 100.0);
        assert!(doc.settings().background.spacing >= crate::UNITS_PER_MM);
    }

    fn text_at(y: f64) -> TextBox {
        TextBox {
            id: StrokeId(0),
            markdown: "note".into(),
            x: 10.0,
            y,
            width: 100.0,
            height: 20.0,
            scale: 1.0,
        }
    }

    #[test]
    fn sheets_take_what_is_on_them_along() {
        let stroke = |x: f64, y: f64| Stroke {
            id: StrokeId(0),
            style: StrokeStyle::default(),
            points: vec![InkPoint {
                x,
                y,
                pressure: 0.5,
                tilt_x: 0.2,
                tilt_y: 0.0,
                t: 0,
            }],
        };
        // Sheets start at 0, 224 and 448.
        let image = Image {
            id: StrokeId(0),
            source: "a.png".into(),
            x: 10.0,
            y: 230.0,
            width: 40.0,
            height: 20.0,
        };
        let mut doc = Document::with_contents(
            PageSettings::default(),
            [stroke(5.0, 10.0), stroke(20.0, 234.0), stroke(30.0, 458.0)],
        )
        .with_images([image])
        .with_texts([text_at(228.0), text_at(460.0)]);
        doc.set_pdf_sheets(vec![(300.0, 200.0); 3]);
        doc.set_bookmarks(
            [(0.0, "one"), (448.0, "three")]
                .map(|(y, title)| Bookmark {
                    x: 0.0,
                    y,
                    title: title.into(),
                })
                .into(),
        );
        let mut edits = with_blank_after(3, 1);
        // The third, a blank one, then the second turned clockwise.
        edits = vec![edits[3], edits[2], edits[1]];
        edits[2].turns = 1;
        doc.rearrange(&edits, |image, turns| format!("{turns}{}", image.source));
        assert_eq!(
            doc.pdf_sheets(),
            [(300.0, 200.0), (300.0, 200.0), (200.0, 300.0)]
        );
        let marks: Vec<_> = doc.bookmarks().iter().map(|b| (b.y, &*b.title)).collect();
        assert_eq!(marks, [(0.0, "three")]);
        let at = |i: usize| {
            let p = doc.strokes()[i].points[0];
            (p.x, p.y, p.tilt_x, p.tilt_y)
        };
        assert_eq!(doc.strokes().len(), 2);
        // 20,10 on a sheet 200 high is 190,20 once turned; the narrower sheet is centred.
        assert_eq!(at(0), (50.0 + 190.0, 448.0 + 20.0, 0.0, 0.2));
        assert_eq!(at(1), (30.0, 10.0, 0.2, 0.0));
        let image = &doc.images()[0];
        assert_eq!(image.source, "1a.png");
        assert_eq!(
            (image.x, image.y, image.width, image.height),
            (50.0 + 174.0, 448.0 + 10.0, 20.0, 40.0)
        );
        // Text stays upright, on its sheet.
        let texts: Vec<_> = doc.texts().iter().map(|t| (t.x, t.y)).collect();
        assert_eq!(texts, [(50.0 + 100.0, 448.0 + 50.0), (10.0, 12.0)]);
    }
}
