use crate::{
    Image, MathBox, PageKind, PageSettings, SHEET_GAP, SheetEdit, SheetRect, Stroke, StrokeId,
    TextBox, sheet_at, stack_sheets,
};
use std::collections::{HashMap, HashSet};

/// Largest coordinate or size a file may hold; anything beyond is dropped when a page is read.
pub const MAX_COORD: f64 = 1e6;
pub const MAX_POINTS: usize = 100_000;
pub const MAX_SHEETS: usize = 10_000;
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

/// Within -180 (left out) to 180 degrees.
pub fn sane_angle(degrees: f64) -> f64 {
    if !degrees.is_finite() {
        return 0.0;
    }
    // Rounded, so a turn and back is none.
    let turn = ((degrees * 1e6).round() / 1e6).rem_euclid(360.0);
    if turn > 180.0 { turn - 360.0 } else { turn }
}

/// When something was written while the page was being recorded.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Moment {
    /// The recording's id: when it was started, as the digits of its date and time.
    pub recording: u64,
    /// Into it.
    pub ms: u32,
}

/// "20261229094500,83200", as files keep it.
impl std::fmt::Display for Moment {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{},{}", self.recording, self.ms)
    }
}

impl std::str::FromStr for Moment {
    type Err = std::num::ParseIntError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let (recording, ms) = s.split_once(',').unwrap_or((s, ""));
        Ok(Self {
            recording: recording.parse()?,
            ms: ms.parse()?,
        })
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
    pub fn as_ref(&self) -> ItemRef<'_> {
        match self {
            Item::Stroke(s) => ItemRef::Stroke(s),
            Item::Image(i) => ItemRef::Image(i),
            Item::Text(t) => ItemRef::Text(t),
            Item::Math(m) => ItemRef::Math(m),
        }
    }

    pub fn id(&self) -> StrokeId {
        self.as_ref().id()
    }

    pub fn with_id(mut self, id: StrokeId) -> Self {
        match &mut self {
            Item::Stroke(s) => s.id = id,
            Item::Image(i) => i.id = id,
            Item::Text(t) => t.id = id,
            Item::Math(m) => m.id = id,
        }
        self
    }

    pub fn moved(mut self, dx: f64, dy: f64) -> Self {
        let shift = |x: &mut f64, y: &mut f64| (*x, *y) = (*x + dx, *y + dy);
        match &mut self {
            Item::Stroke(s) => s.shift(dx, dy),
            Item::Image(i) => shift(&mut i.x, &mut i.y),
            Item::Text(t) => shift(&mut t.x, &mut t.y),
            Item::Math(m) => shift(&mut m.x, &mut m.y),
        }
        self
    }

    /// Within bounds, or None if nothing drawable is left.
    fn sanitized(mut self) -> Option<Self> {
        let boxed =
            |x: f64, y: f64, w: f64, h: f64| sane(x) && sane(y) && sane_size(w) && sane_size(h);
        let drawable = match &mut self {
            Item::Stroke(s) => {
                s.points.retain(|p| sane(p.x) && sane(p.y));
                s.points.truncate(MAX_POINTS);
                s.style.width = if s.style.width.is_finite() {
                    s.style.width.clamp(0.1, 500.0)
                } else {
                    3.0
                };
                !s.points.is_empty()
            }
            Item::Image(i) => {
                i.angle = sane_angle(i.angle);
                boxed(i.x, i.y, i.width, i.height)
            }
            Item::Text(t) => {
                t.angle = sane_angle(t.angle);
                t.scale = sane_scale(t.scale);
                boxed(t.x, t.y, t.width, t.height)
            }
            Item::Math(m) => {
                m.angle = sane_angle(m.angle);
                m.scale = sane_scale(m.scale);
                boxed(m.x, m.y, m.width, m.height)
            }
        };
        drawable.then_some(self)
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

    /// The box of anything but ink before it is turned, and its clockwise degrees.
    pub fn placement(&self) -> Option<(SheetRect, f64)> {
        Some(match self {
            ItemRef::Stroke(_) => return None,
            ItemRef::Image(i) => ((i.x, i.y, i.width, i.height), i.angle),
            ItemRef::Text(t) => ((t.x, t.y, t.width, t.height), t.angle),
            ItemRef::Math(m) => ((m.x, m.y, m.width, m.height), m.angle),
        })
    }

    /// The bounds of anything but ink as it lies turned.
    pub fn area(&self) -> Option<SheetRect> {
        let ((x, y, w, h), angle) = self.placement()?;
        if angle == 0.0 {
            return Some((x, y, w, h));
        }
        let (sin, cos) = angle.to_radians().sin_cos();
        let (sin, cos) = (sin.abs(), cos.abs());
        let (width, height) = (w * cos + h * sin, w * sin + h * cos);
        let (left, top) = (x + (w - width) / 2.0, y + (h - height) / 2.0);
        Some((left, top, width, height))
    }

    /// The sheet an item belongs to: a stroke starts on it, anything else has its middle there,
    /// however it is turned.
    pub fn sheet(&self, sheets: &[SheetRect]) -> Option<usize> {
        let y = match self {
            ItemRef::Stroke(s) => s.points.first()?.y,
            _ => {
                let ((_, y, _, h), _) = self.placement()?;
                y + h / 2.0
            }
        };
        sheet_at(sheets, y)
    }

    pub fn to_item(self) -> Item {
        match self {
            ItemRef::Stroke(s) => Item::Stroke(s.clone()),
            ItemRef::Image(i) => Item::Image(i.clone()),
            ItemRef::Text(t) => Item::Text(t.clone()),
            ItemRef::Math(m) => Item::Math(m.clone()),
        }
    }
}

macro_rules! into_item {
    ($($kind:ident($ty:ty)),*) => {$(
        impl From<$ty> for Item {
            fn from(item: $ty) -> Self {
                Item::$kind(item)
            }
        }
    )*};
}

into_item!(Stroke(Stroke), Image(Image), Text(TextBox), Math(MathBox));

fn insert_at<T>(items: &mut Vec<T>, index: usize, item: T) {
    items.insert(index.min(items.len()), item);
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
    /// Of what was written during a recording. Removed items keep theirs, like their place.
    moments: HashMap<StrokeId, Moment>,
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

    /// The same for items of which some were written during a recording.
    pub fn with_timed_items(
        settings: PageSettings,
        items: impl IntoIterator<Item = (Item, Option<Moment>)>,
    ) -> Self {
        let mut doc = Self::with_items(settings, []);
        for (item, moment) in items {
            let last = doc.next_id;
            doc.extend([item]);
            if doc.next_id > last {
                doc.set_moment(StrokeId(doc.next_id), moment);
            }
        }
        doc
    }

    /// More items on top of the ones there.
    pub fn with<T: Into<Item>>(mut self, items: impl IntoIterator<Item = T>) -> Self {
        self.extend(items.into_iter().map(Into::into));
        self
    }

    fn extend(&mut self, items: impl IntoIterator<Item = Item>) {
        for item in items.into_iter().filter_map(Item::sanitized) {
            let id = self.alloc_id();
            self.insert(usize::MAX, item.with_id(id));
        }
    }

    /// Among the items of its kind; on top unless it was on the page before.
    pub(crate) fn insert(&mut self, index: usize, item: Item) {
        self.next_id = self.next_id.max(item.id().0);
        self.stack_on_top(item.id());
        self.version += 1;
        match item {
            Item::Stroke(s) => insert_at(&mut self.strokes, index, s),
            Item::Image(i) => insert_at(&mut self.images, index, i),
            Item::Text(t) => insert_at(&mut self.texts, index, t),
            Item::Math(m) => insert_at(&mut self.maths, index, m),
        }
    }

    pub(crate) fn remove(&mut self, ids: &HashSet<StrokeId>) {
        self.version += 1;
        self.strokes.retain(|s| !ids.contains(&s.id));
        self.images.retain(|i| !ids.contains(&i.id));
        self.texts.retain(|t| !ids.contains(&t.id));
        self.maths.retain(|m| !ids.contains(&m.id));
    }

    /// Items with these ids become these. Outside the undo history, for sizes, which follow
    /// from the contents.
    pub fn replace(&mut self, items: &[Item]) {
        self.version += 1;
        let new: HashMap<StrokeId, &Item> = items.iter().map(|i| (i.id(), i)).collect();
        macro_rules! replace_in {
            ($($list:ident: $kind:ident),*) => {$(
                for old in &mut self.$list {
                    if let Some(Item::$kind(item)) = new.get(&old.id) {
                        old.clone_from(item);
                    }
                }
            )*};
        }
        replace_in!(strokes: Stroke, images: Image, texts: Text, maths: Math);
    }

    pub(crate) fn rewrite_texts(&mut self, rewrite: &dyn Fn(&str) -> Option<String>) -> bool {
        let mut changed = false;
        for text in &mut self.texts {
            changed |= text.rewrite(rewrite);
        }
        self.version += u64::from(changed);
        changed
    }

    pub fn stroke(&self, id: StrokeId) -> Option<&Stroke> {
        self.strokes.iter().find(|i| i.id == id)
    }

    pub fn image(&self, id: StrokeId) -> Option<&Image> {
        self.images.iter().find(|i| i.id == id)
    }

    pub fn text(&self, id: StrokeId) -> Option<&TextBox> {
        self.texts.iter().find(|i| i.id == id)
    }

    pub fn math(&self, id: StrokeId) -> Option<&MathBox> {
        self.maths.iter().find(|i| i.id == id)
    }

    pub fn texts(&self) -> &[TextBox] {
        &self.texts
    }

    pub fn maths(&self) -> &[MathBox] {
        &self.maths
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
            .chain(self.unordered().filter_map(|i| i.area()).map(|a| a.1 + a.3))
            .fold(0.0, f64::max)
    }

    pub fn sheets_used(&self) -> Option<usize> {
        let (_, h) = self.settings.kind.sheet_size()?;
        let pitch = h + SHEET_GAP;
        Some(((self.content_bottom() / pitch).floor() as usize + 1).min(MAX_SHEETS))
    }

    /// The PDF's sheets in a new order, each taking what is on it along; ids stay.
    /// What is on sheets left out is removed. Ink and pictures turn with their sheet; text and
    /// formulas stay as they are, to be read.
    pub fn rearrange(&mut self, edits: &[SheetEdit]) {
        self.rearrange_with(edits, &[]);
    }

    /// The same with sheets of these sizes added after the ones there, for the edits to place.
    pub fn rearrange_with(&mut self, edits: &[SheetEdit], added: &[(f64, f64)]) {
        let old = stack_sheets(&self.pdf_sheets);
        let known = [&self.pdf_sheets[..], added].concat();
        let sizes: Vec<(f64, f64)> = edits
            .iter()
            .map(|e| {
                let (w, h) = known[e.from];
                if e.turns % 2 == 1 { (h, w) } else { (w, h) }
            })
            .collect();
        let new = stack_sheets(&sizes);
        let mut moves: Vec<Option<SheetTurn>> = vec![None; old.len()];
        let stays = |e: &SheetEdit| !e.blank && e.from < old.len();
        for (edit, &to) in edits.iter().zip(&new).filter(|(e, _)| stays(e)) {
            moves[edit.from] = Some(SheetTurn {
                from: old[edit.from],
                to,
                turns: edit.turns % 4,
            });
        }
        let turn_at = |y: f64| moves[sheet_at(&old, y)?];
        let turn_of = |item: ItemRef| moves[item.sheet(&old)?];

        self.version += 1;
        self.pdf_sheets = sizes;
        self.strokes.retain_mut(|stroke| {
            let Some(turn) = turn_of(ItemRef::Stroke(stroke)) else {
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
            let Some(turn) = turn_of(ItemRef::Image(image)) else {
                return false;
            };
            let (w, h) = (image.width / 2.0, image.height / 2.0);
            let (x, y) = turn.point(image.x + w, image.y + h);
            (image.x, image.y) = (x - w, y - h);
            image.angle = sane_angle(image.angle + 90.0 * f64::from(turn.turns));
            true
        });
        let settle = |turn: Option<SheetTurn>, x: &mut f64, y: &mut f64, w: f64, h: f64| {
            if let Some(turn) = turn {
                (*x, *y) = turn.upright((*x, *y, w, h));
            }
            turn.is_some()
        };
        self.texts.retain_mut(|t| {
            let turn = turn_of(ItemRef::Text(t));
            settle(turn, &mut t.x, &mut t.y, t.width, t.height)
        });
        self.maths.retain_mut(|m| {
            let turn = turn_of(ItemRef::Math(m));
            settle(turn, &mut m.x, &mut m.y, m.width, m.height)
        });
        let mut bookmarks = std::mem::take(&mut self.bookmarks);
        bookmarks.retain_mut(|b| settle(turn_at(b.y), &mut b.x, &mut b.y, 0.0, 0.0));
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

    fn stack_on_top(&mut self, id: StrokeId) {
        if !self.z.contains_key(&id) {
            self.z_top += 1;
            self.z.insert(id, self.z_top);
        }
    }

    /// New pieces of an item (cut by the eraser) stay where the item was.
    pub(crate) fn stack_like(&mut self, ids: impl IntoIterator<Item = StrokeId>, like: StrokeId) {
        let z = self.z(like);
        for id in ids {
            self.z.insert(id, z);
        }
    }

    /// Pieces of a stroke were written when that part of it was.
    pub(crate) fn time_like(&mut self, pieces: &[Stroke], original: &Stroke) {
        let Some(moment) = self.moment(original.id) else {
            return;
        };
        let start = |s: &Stroke| s.points.first().map_or(0, |p| p.t);
        for piece in pieces {
            let later = start(piece).wrapping_sub(start(original));
            let ms = moment.ms.saturating_add(later);
            self.moments.insert(piece.id, Moment { ms, ..moment });
        }
    }

    pub fn moment(&self, id: StrokeId) -> Option<Moment> {
        self.moments.get(&id).copied()
    }

    pub fn set_moment(&mut self, id: StrokeId, moment: Option<Moment>) {
        match moment {
            Some(moment) => self.moments.insert(id, moment),
            None => self.moments.remove(&id),
        };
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

    /// Every item, by kind.
    pub fn unordered(&self) -> impl Iterator<Item = ItemRef<'_>> {
        let strokes = self.strokes.iter().map(ItemRef::Stroke);
        strokes
            .chain(self.images.iter().map(ItemRef::Image))
            .chain(self.texts.iter().map(ItemRef::Text))
            .chain(self.maths.iter().map(ItemRef::Math))
    }

    /// Every item, bottom first.
    pub fn items(&self) -> Vec<ItemRef<'_>> {
        let mut items: Vec<ItemRef<'_>> = self.unordered().collect();
        items.sort_by_cached_key(|i| self.stack_key(i.id()));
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

    #[test]
    fn pieces_keep_when_they_were_written() {
        let point = |x: f64, t: u32| InkPoint {
            t,
            ..InkPoint::at(x, 0.0)
        };
        let stroke = Stroke {
            id: StrokeId(0),
            style: StrokeStyle::default(),
            points: vec![point(0.0, 5000), point(5.0, 5100), point(10.0, 5200)],
        };
        let moment: Moment = "20261229094500,83200".parse().unwrap();
        assert_eq!(moment.to_string(), "20261229094500,83200");
        assert!("20261229094500".parse::<Moment>().is_err());
        let unwritten = Item::Stroke(Stroke {
            points: Vec::new(),
            ..stroke.clone()
        });
        let mut doc = Document::with_timed_items(
            PageSettings::default(),
            [(unwritten, None), (stroke.into(), Some(moment))],
        );
        let original = doc.strokes()[0].clone();
        assert_eq!(doc.moment(original.id), Some(moment));
        let pieces = [0..1, 2..3].map(|part| Stroke {
            id: doc.alloc_id(),
            points: original.points[part].to_vec(),
            ..original
        });
        let ids = [pieces[0].id, pieces[1].id];
        let mut history = crate::History::new();
        let cut = crate::Command::split(&doc, original.id, pieces.into()).unwrap();
        history.apply(&mut doc, cut);
        let times = ids.map(|id| doc.moment(id).unwrap().ms);
        assert_eq!(times, [83_200, 83_400]);
        history.undo(&mut doc);
        assert_eq!(doc.moment(original.id), Some(moment));
    }

    #[test]
    fn a_turned_picture_stays_with_the_sheet_its_middle_is_on() {
        // Upright it starts on the second sheet; turned it reaches 40 into the first.
        let picture = |angle: f64| Image {
            id: StrokeId(0),
            source: "a.png".into(),
            x: 100.0,
            y: 228.0,
            width: 120.0,
            height: 40.0,
            angle,
        };
        for angle in [0.0, 45.0, 90.0] {
            let mut doc =
                Document::with_contents(PageSettings::default(), []).with([picture(angle)]);
            doc.set_pdf_sheets(vec![(300.0, 200.0); 2]);
            let mut without_second = doc.clone();
            without_second.rearrange(&[SheetEdit::keep(0)]);
            assert!(without_second.images().is_empty(), "{angle}");
            doc.rearrange(&[SheetEdit::keep(1)]);
            assert_eq!(doc.images().len(), 1, "{angle}");
            assert_eq!(doc.images()[0].y, 4.0);
        }
    }

    fn text_at(y: f64) -> TextBox {
        TextBox {
            id: StrokeId(0),
            markdown: "note".into(),
            x: 10.0,
            y,
            width: 100.0,
            height: 20.0,
            angle: 0.0,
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
            angle: 0.0,
        };
        let mut doc = Document::with_contents(
            PageSettings::default(),
            [stroke(5.0, 10.0), stroke(20.0, 234.0), stroke(30.0, 458.0)],
        )
        .with([image])
        .with([text_at(228.0), text_at(460.0)]);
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
        doc.rearrange(&edits);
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
        assert_eq!(image.angle, 90.0);
        assert_eq!((image.width, image.height), (40.0, 20.0));
        let (x, y, w, h) = ItemRef::Image(image).area().unwrap();
        let expected = [50.0 + 174.0, 448.0 + 10.0, 20.0, 40.0];
        for (is, should) in [x, y, w, h].into_iter().zip(expected) {
            assert!((is - should).abs() < 1e-9, "{is} is not {should}");
        }
        // Text stays upright, on its sheet.
        let texts: Vec<_> = doc.texts().iter().map(|t| (t.x, t.y)).collect();
        assert_eq!(texts, [(50.0 + 100.0, 448.0 + 50.0), (10.0, 12.0)]);
    }
}
