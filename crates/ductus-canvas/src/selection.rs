use crate::math::math_paths;
use crate::{Canvas, Gesture, PASTE_OFFSET, SELECTION_COLOR, TileLayer, ToolMode, union};
use ductus_core::{
    Command, Image, Item, ItemRef, PageKind, Png, Rgba, Stroke, StrokeId, Tool, sane_angle,
};
use ductus_ink::{item_box, item_rect};
use ductus_render::{Picture, StrokePath, Viewport};
use kurbo::{Affine, Point, Rect, Vec2};
use std::cell::OnceCell;
use std::collections::{HashMap, HashSet};
use tiny_skia::Pixmap;

const FRAME_PAD: f64 = 6.0;
const GRIP_REACH: f64 = 16.0;
/// How far below the frame the rotation grip sits, in screen pixels.
const ROTATE_GRIP: f64 = 26.0;
const TAP_LENGTH: f64 = 8.0;
const TAP_REACH: f64 = 6.0;
const INSERT_SHARE: f64 = 0.7;
/// PNG bytes and, if not as large as its pixels, a size in document units.
pub type NewPicture = (Vec<u8>, Option<(f64, f64)>);
/// Between the pages of a printout, in document units.
const PICTURE_GAP: f64 = 16.0;

pub(crate) struct PictureData {
    bytes: Png,
    /// Decoded when first drawn, so a page opens without decoding pictures out of sight.
    picture: OnceCell<Option<Picture>>,
    dark: OnceCell<Option<Picture>>,
}

impl PictureData {
    pub(crate) fn bytes(&self) -> Png {
        self.bytes.clone()
    }

    fn picture(&self, dark: bool) -> Option<&Picture> {
        let picture = self
            .picture
            .get_or_init(|| Picture::decode_png(&self.bytes))
            .as_ref();
        if !dark {
            return picture;
        }
        self.dark
            .get_or_init(|| picture.map(Picture::for_dark_page))
            .as_ref()
    }

    pub(crate) fn drop_dark(&mut self) {
        self.dark = OnceCell::new();
    }
}

#[derive(Default, Clone)]
pub(crate) struct Clipboard {
    /// Bottom first.
    items: Vec<Item>,
    /// PNG bytes of the copied pictures, by source name, so they paste onto other pages too.
    pictures: HashMap<String, Png>,
}

fn inside(polygon: &[Point], p: Point) -> bool {
    let mut result = false;
    let n = polygon.len();
    for i in 0..n {
        let (a, b) = (polygon[i], polygon[(i + n - 1) % n]);
        if (a.y > p.y) != (b.y > p.y) && p.x < (b.x - a.x) * (p.y - a.y) / (b.y - a.y) + a.x {
            result = !result;
        }
    }
    result
}

pub(crate) fn transformed(item: ItemRef, t: Affine) -> Item {
    let mut out = item.to_item();
    let [a, b, c, d, dx, dy] = t.as_coeffs();
    if [a, b, c, d] == [1.0, 0.0, 0.0, 1.0] {
        return out.moved(dx, dy);
    }
    let scale = scale_of(t);
    let place = |x: &mut f64, y: &mut f64, w: &mut f64, h: &mut f64, angle: &mut f64| {
        let center = t * Point::new(*x + *w / 2.0, *y + *h / 2.0);
        (*w, *h) = (*w * scale, *h * scale);
        (*x, *y) = (center.x - *w / 2.0, center.y - *h / 2.0);
        // A flipped box leans the other way; what it shows can't be mirrored.
        *angle = sane_angle(if t.determinant() < 0.0 {
            -*angle
        } else {
            *angle + b.atan2(a).to_degrees()
        });
    };
    match &mut out {
        Item::Stroke(s) => {
            for p in &mut s.points {
                let q = t * Point::new(p.x, p.y);
                (p.x, p.y) = (q.x, q.y);
            }
            s.style.width *= scale;
        }
        Item::Image(i) => {
            place(
                &mut i.x,
                &mut i.y,
                &mut i.width,
                &mut i.height,
                &mut i.angle,
            );
        }
        Item::Text(b) => {
            place(
                &mut b.x,
                &mut b.y,
                &mut b.width,
                &mut b.height,
                &mut b.angle,
            );
            b.scale *= scale;
        }
        Item::Math(m) => {
            place(
                &mut m.x,
                &mut m.y,
                &mut m.width,
                &mut m.height,
                &mut m.angle,
            );
            m.scale *= scale;
        }
    }
    out
}

/// Clockwise from the top left.
pub(crate) fn corners(r: Rect) -> [Point; 4] {
    [
        Point::new(r.x0, r.y0),
        Point::new(r.x1, r.y0),
        Point::new(r.x1, r.y1),
        Point::new(r.x0, r.y1),
    ]
}

pub(crate) fn around(center: Vec2, t: Affine) -> Affine {
    Affine::translate(center) * t * Affine::translate(-center)
}

fn scale_of(t: Affine) -> f64 {
    t.determinant().abs().sqrt()
}

/// Touching edges don't count, unlike Rect::overlaps.
fn overlaps(a: Rect, b: Rect) -> bool {
    a.x0 < b.x1 && b.x0 < a.x1 && a.y0 < b.y1 && b.y0 < a.y1
}

/// New stacking order for layering: 0 bring to front, 1 bring forward,
/// 2 send backward, 3 send to back. Later items lie on top.
fn reorder_order(
    items: &[(StrokeId, Rect)],
    selected: &HashSet<StrokeId>,
    mode: u8,
) -> Vec<StrokeId> {
    let (chosen, rest): (Vec<StrokeId>, Vec<StrokeId>) = items
        .iter()
        .map(|(id, _)| *id)
        .partition(|id| selected.contains(id));
    match mode {
        0 => rest.into_iter().chain(chosen).collect(),
        3 => chosen.into_iter().chain(rest).collect(),
        _ => {
            // A step goes past the next item that overlaps: passing one elsewhere on the page
            // changes nothing to see. The item nearest that end moves first, keeping their order.
            let forward = mode == 1;
            let mut out = items.to_vec();
            let picks: Vec<StrokeId> = if forward {
                chosen.into_iter().rev().collect()
            } else {
                chosen
            };
            for id in picks {
                let Some(i) = out.iter().position(|(o, _)| *o == id) else {
                    continue;
                };
                let rect = out[i].1;
                let past = |&(o, r): &(StrokeId, Rect)| !selected.contains(&o) && overlaps(r, rect);
                let target = if forward {
                    out[i + 1..].iter().position(past).map(|k| i + 1 + k)
                } else {
                    out[..i].iter().rposition(past)
                };
                if let Some(j) = target {
                    let item = out.remove(i);
                    out.insert(j, item);
                }
            }
            out.into_iter().map(|(id, _)| id).collect()
        }
    }
}

impl Canvas {
    pub fn transforming(&self) -> bool {
        matches!(
            self.gesture,
            Some(
                Gesture::MovingSelection { .. }
                    | Gesture::ScalingSelection { .. }
                    | Gesture::RotatingSelection { .. }
                    | Gesture::Spacing { .. }
            )
        )
    }

    /// Dragged and erased items leave the base layer; the overlay shows them meanwhile.
    pub(crate) fn is_hidden(&self, id: StrokeId) -> bool {
        self.erased.contains(&id)
            || self.is_later(id)
            || (self.transforming() && self.selection.contains(&id))
            || self.math_draft_target() == Some(id)
    }

    pub(crate) fn selected_strokes(&self) -> impl Iterator<Item = &Stroke> {
        self.doc
            .strokes()
            .iter()
            .filter(|s| self.selection.contains(&s.id))
    }

    fn selected(&self) -> impl Iterator<Item = ItemRef<'_>> {
        self.doc
            .unordered()
            .filter(|i| self.selection.contains(&i.id()))
    }

    pub(crate) fn selection_bounds(&self) -> Option<Rect> {
        union(self.selected().map(item_rect))
    }

    /// Keeps a move on the sheets, which exports cut off at; paper grows downwards, PDFs don't.
    pub(crate) fn clamp_move(&self, delta: Vec2) -> Vec2 {
        let Some(bounds) = self.selection_bounds() else {
            return delta;
        };
        let sheets = self.doc.sheets(1);
        if sheets.is_empty() {
            return delta;
        }
        let left = sheets.iter().map(|s| s.0).fold(f64::INFINITY, f64::min);
        let right = sheets
            .iter()
            .map(|s| s.0 + s.2)
            .fold(f64::NEG_INFINITY, f64::max);
        let bottom = sheets.last().map_or(f64::INFINITY, |s| s.1 + s.3);
        let fit = |delta: f64, low: f64, high: f64, min: f64, max: f64| {
            // Wider than the sheets: not clamped.
            if high - low > max - min {
                delta
            } else {
                delta.clamp(min - low, max - high)
            }
        };
        let x = fit(delta.x, bounds.x0, bounds.x1, left, right);
        let y = if matches!(self.doc.settings().kind, PageKind::Pdf) {
            fit(delta.y, bounds.y0, bounds.y1, 0.0, bottom)
        } else {
            delta.y.max(-bounds.y0.max(0.0))
        };
        Vec2::new(x, y)
    }

    fn selection_frame(&self) -> Option<Rect> {
        self.frame_moved(self.selection_transform)
    }

    fn frame_moved(&self, t: Affine) -> Option<Rect> {
        let pad = FRAME_PAD / self.view.zoom;
        let b = t.transform_rect_bbox(self.selection_bounds()?);
        Some(b.inflate(pad, pad))
    }

    /// A plain move shifts the overlay tiles drawn when it began instead of drawing new ones.
    pub(crate) fn overlay_shift(&self) -> Option<Vec2> {
        match self.gesture {
            Some(Gesture::MovingSelection { .. } | Gesture::Spacing { .. })
                if self.mark.is_none() && self.math_draft.is_none() =>
            {
                Some(self.selection_transform.translation())
            }
            _ => None,
        }
    }

    /// What the overlay is drawn with; a shifted overlay is drawn unmoved.
    fn overlay_transform(&self) -> Affine {
        match self.overlay_shift() {
            Some(_) => Affine::IDENTITY,
            None => self.selection_transform,
        }
    }

    /// What makes room for the space tool isn't the user's selection.
    pub fn selection_count(&self) -> usize {
        if self.spacing_line().is_some() {
            return 0;
        }
        self.selection.len()
    }

    pub fn selection_has_ink(&self) -> bool {
        self.selected_strokes().any(|s| s.style.tool == Tool::Pen)
    }

    pub fn selection_screen_rect(&self) -> Option<Rect> {
        if self.spacing_line().is_some() {
            return None;
        }
        Some(self.view.to_screen_rect(self.selection_frame()?))
    }

    pub fn clear_selection(&mut self) {
        if !self.selection.is_empty() {
            self.selection.clear();
            self.selection_transform = Affine::IDENTITY;
            self.redraw_overlay();
        }
    }

    pub fn is_selected(&self, id: StrokeId) -> bool {
        self.selection.contains(&id)
    }

    pub fn select_all(&mut self) {
        self.selection = self.shown().map(|i| i.id()).collect();
        self.redraw_overlay();
    }

    pub(crate) fn begin_selection_gesture(&mut self, at: Point) -> Gesture {
        if let Some(gesture) = self.grab_selection(at) {
            return gesture;
        }
        self.clear_selection();
        Gesture::Lasso { points: vec![at] }
    }

    /// The hand takes the selection, else selects the box under it.
    pub(crate) fn begin_hand_gesture(&mut self, at: Point) -> Option<Gesture> {
        if let Some(gesture) = self.grab_selection(at) {
            return Some(gesture);
        }
        self.clear_selection();
        let id = self.object_at(at)?;
        self.selection = HashSet::from([id]);
        if let Some(bounds) = self.selection_bounds() {
            self.tiles.invalidate(TileLayer::Base, bounds);
        }
        Some(Gesture::MovingSelection { start: at })
    }

    /// A drag on a corner grip scales the selection; inside its frame, it moves.
    fn grab_selection(&mut self, at: Point) -> Option<Gesture> {
        let (frame, bounds) = (self.selection_frame()?, self.selection_bounds()?);
        let reach = GRIP_REACH / self.view.zoom;
        let near = |p: Point| (at - p).hypot() <= reach;
        let turn = Point::new(frame.center().x, frame.y1 + ROTATE_GRIP / self.view.zoom);
        let corners = corners(frame);
        let gesture = if near(turn) {
            Gesture::RotatingSelection {
                center: bounds.center(),
                start: at,
                from: self.lone_angle(),
            }
        } else if let Some(i) = corners.iter().position(|&c| near(c)) {
            Gesture::ScalingSelection {
                anchor: corners[(i + 2) % 4],
                start: corners[i],
            }
        } else if frame.contains(at) {
            Gesture::MovingSelection { start: at }
        } else {
            return None;
        };
        // The selection moves from the base layer to the overlay.
        self.tiles.invalidate(TileLayer::Base, bounds);
        Some(gesture)
    }

    /// How far a single selected box is turned already.
    fn lone_angle(&self) -> f64 {
        let mut selected = self.selected().filter_map(|i| i.placement());
        match (self.selection.len(), selected.next()) {
            (1, Some((_, angle))) => angle,
            _ => 0.0,
        }
    }

    pub(crate) fn finish_lasso(&mut self, points: &[Point]) {
        let length: f64 = points.windows(2).map(|w| (w[1] - w[0]).hypot()).sum();
        if length * self.view.zoom < TAP_LENGTH {
            if let Some(&at) = points.first() {
                self.selection = self.item_at(at).into_iter().collect();
            }
            self.redraw_overlay();
        } else {
            self.select_inside(points);
        }
    }

    pub(crate) fn topmost(&self, hit: impl Fn(ItemRef) -> bool) -> Option<StrokeId> {
        let hits = self.shown().filter(|i| hit(*i));
        hits.map(|i| i.id())
            .max_by_key(|id| self.doc.stack_key(*id))
    }

    /// Whether anything but ink is there; formulas are a little easier to hit.
    pub(crate) fn box_covers(&self, item: ItemRef, at: Point) -> bool {
        let slack = match item {
            ItemRef::Stroke(_) => return false,
            ItemRef::Math(_) => TAP_REACH / self.view.zoom,
            _ => 0.0,
        };
        let (rect, turn) = item_box(item);
        rect.inflate(slack, slack).contains(turn.inverse() * at)
    }

    /// The topmost item there.
    pub(crate) fn item_at(&self, at: Point) -> Option<StrokeId> {
        let reach = TAP_REACH / self.view.zoom;
        self.topmost(|i| match i {
            ItemRef::Stroke(s) => ductus_ink::hits_circle(s, at, reach),
            _ => self.box_covers(i, at),
        })
    }

    /// What the hand picks up: everything but ink, which it would otherwise grab when panning.
    pub(crate) fn object_at(&self, at: Point) -> Option<StrokeId> {
        self.topmost(|i| self.box_covers(i, at))
    }

    pub(crate) fn select_inside(&mut self, lasso: &[Point]) {
        self.selection = if lasso.len() < 3 {
            HashSet::new()
        } else {
            let taken = |item: &ItemRef| match item {
                ItemRef::Stroke(s) => {
                    let points = s.points.iter();
                    let hits = points.filter(|p| inside(lasso, Point::new(p.x, p.y)));
                    hits.count() * 2 > s.points.len()
                }
                _ => inside(lasso, item_rect(*item).center()),
            };
            let items = self.shown().filter(taken);
            items.map(|i| i.id()).collect()
        };
        self.redraw_overlay();
    }

    pub(crate) fn finish_transform(&mut self) {
        let t = std::mem::replace(&mut self.selection_transform, Affine::IDENTITY);
        self.apply_transform(t);
    }

    fn apply_transform(&mut self, t: Affine) {
        let Some(bounds) = self.selection_bounds() else {
            return;
        };
        self.tiles.invalidate(TileLayer::Base, bounds);
        if t == Affine::IDENTITY {
            self.redraw_overlay();
            return;
        }
        self.tiles.invalidate(
            TileLayer::Base,
            t.transform_rect_bbox(bounds).inflate(4.0, 4.0),
        );
        let before: Vec<Item> = self.selected().map(ItemRef::to_item).collect();
        let after = before.iter().map(|i| transformed(i.as_ref(), t)).collect();
        for id in &self.selection {
            self.paths.remove(id);
        }
        self.commit(Command::Replace { before, after });
        self.redraw_overlay();
    }

    /// Flipping changes something: ink is mirrored, or several items trade places.
    /// A picture or box alone can't be stored mirrored.
    pub fn selection_flips(&self) -> bool {
        self.selected_strokes().next().is_some() || self.selection.len() > 1
    }

    pub fn flip_selection(&mut self, horizontal: bool) {
        if !self.selection_flips() {
            return;
        }
        let Some(bounds) = self.selection_bounds() else {
            return;
        };
        let center = bounds.center().to_vec2();
        let (x, y) = if horizontal { (-1.0, 1.0) } else { (1.0, -1.0) };
        self.apply_transform(around(center, Affine::scale_non_uniform(x, y)));
    }

    pub fn rotate_selection(&mut self, quarter_turns: i32) {
        let Some(bounds) = self.selection_bounds() else {
            return;
        };
        let center = bounds.center().to_vec2();
        let angle = std::f64::consts::FRAC_PI_2 * f64::from(quarter_turns);
        self.apply_transform(around(center, Affine::rotate(angle)));
    }

    /// Moves the selection up or down the one stack every kind of item shares.
    pub fn reorder_selection(&mut self, mode: u8) {
        if mode > 3 {
            return;
        }
        let items: Vec<(StrokeId, Rect)> = self
            .stack()
            .entries
            .iter()
            .map(|e| (e.id, e.rect))
            .collect();
        let order = reorder_order(&items, &self.selection, mode);
        if order.iter().eq(items.iter().map(|(id, _)| id)) {
            return;
        }
        let Some(cmd) = Command::restack(&self.doc, &order) else {
            return;
        };
        if let Some(b) = self.selection_bounds() {
            self.tiles.invalidate(TileLayer::Base, b.inflate(4.0, 4.0));
        }
        self.history.apply(&mut self.doc, cmd);
        self.redraw_overlay();
    }

    pub fn delete_selection(&mut self) {
        if let Some(b) = self.selection_bounds() {
            self.tiles.invalidate(TileLayer::Base, b);
        }
        if let Some(cmd) = Command::remove(&self.doc, &self.selection) {
            self.commit(cmd);
        }
        self.clear_selection();
    }

    pub fn copy_selection(&mut self) {
        let items = self.doc.items().into_iter();
        let items: Vec<Item> = items
            .filter(|i| self.selection.contains(&i.id()))
            .map(ItemRef::to_item)
            .collect();
        let images = items.iter().filter_map(|i| match i {
            Item::Image(image) => Some(&image.source),
            _ => None,
        });
        let pictures = images
            .filter_map(|name| Some((name.clone(), self.pictures.get(name)?.bytes.clone())))
            .collect();
        *self.clipboard.borrow_mut() = Clipboard { items, pictures };
    }

    pub fn cut_selection(&mut self) {
        self.copy_selection();
        self.delete_selection();
    }

    pub fn can_paste(&self) -> bool {
        !self.clipboard.borrow().items.is_empty()
    }

    pub fn paste(&mut self) {
        let Clipboard { items, pictures } = self.clipboard.borrow().clone();
        let Some(bounds) = union(items.iter().map(|i| item_rect(i.as_ref()))) else {
            return;
        };
        let visible = self.view.visible_doc_rect();
        // Copied out of view (further down, or on another page), the paste lands in view.
        let t = Affine::translate(if overlaps(bounds, visible) {
            Vec2::new(PASTE_OFFSET, PASTE_OFFSET)
        } else {
            visible.center() - bounds.center()
        });
        // The pasted pictures render here, on whatever page receives the paste.
        for (name, bytes) in &pictures {
            if !self.pictures.contains_key(name) {
                self.add_picture(name, bytes.clone());
            }
        }
        let items: Vec<Item> = items
            .iter()
            .map(|i| transformed(i.as_ref(), t).with_id(self.doc.alloc_id()))
            .collect();
        self.selection = items.iter().map(Item::id).collect();
        for item in &items {
            self.tiles
                .invalidate(TileLayer::Base, item_rect(item.as_ref()));
        }
        // The next paste lands a step further along.
        self.clipboard.borrow_mut().items.clone_from(&items);
        self.commit(Command::Add(items));
        self.redraw_overlay();
    }

    pub fn recolor_selection(&mut self, color: Rgba) {
        let changed = |s: &&Stroke| s.style.tool == Tool::Pen && s.style.color != color;
        let strokes: Vec<Stroke> = self.selected_strokes().filter(changed).cloned().collect();
        if strokes.is_empty() {
            return;
        }
        for s in &strokes {
            self.paths.remove(&s.id);
            self.tiles
                .invalidate(TileLayer::Base, ductus_ink::bounds(s));
        }
        let before = strokes.iter().cloned().map(Item::Stroke).collect();
        let recolored = |mut s: Stroke| {
            s.style.color = color;
            Item::Stroke(s)
        };
        let after = strokes.into_iter().map(recolored).collect();
        self.commit(Command::Replace { before, after });
    }

    /// PNG bytes the page's images show; ones that don't decode show nothing.
    pub fn add_picture(&mut self, name: &str, bytes: impl Into<Png>) {
        self.pictures.insert(
            name.to_owned(),
            PictureData {
                bytes: bytes.into(),
                picture: OnceCell::new(),
                dark: OnceCell::new(),
            },
        );
        for image in self.doc.images().iter().filter(|i| i.source == name) {
            self.tiles
                .invalidate(TileLayer::Base, item_rect(ItemRef::Image(image)));
        }
    }

    pub fn picture_bytes(&self, name: &str) -> Option<Png> {
        Some(self.pictures.get(name)?.bytes.clone())
    }

    pub fn insert_picture(&mut self, bytes: Vec<u8>, at: Option<Point>) -> bool {
        self.insert_pictures(vec![(bytes, None)], at)
    }

    /// Pictures one below the other (the pages of a PDF printout), as one step to undo.
    pub fn insert_pictures(&mut self, pictures: Vec<NewPicture>, at: Option<Point>) -> bool {
        let mut placed = Vec::new();
        for (bytes, size) in pictures {
            let name = ductus_core::picture_name(&bytes);
            self.add_picture(&name, bytes);
            let Some((w, h)) = self.pictures[&name].picture(false).map(Picture::size) else {
                self.pictures.remove(&name);
                continue;
            };
            // Screenshots of high-density screens have more pixels than points.
            let size = size.unwrap_or((f64::from(w) / self.view.dpr, f64::from(h) / self.view.dpr));
            placed.push((name, size));
        }
        if placed.is_empty() {
            return false;
        }
        let visible = self.view.visible_doc_rect();
        let mut room = (visible.width(), visible.height());
        if let PageKind::Paper { .. } | PageKind::Pdf = self.doc.settings().kind
            && let Some(sheet) = self.layout.sheet_rects().first()
        {
            room.0 = room.0.min(sheet.width());
        }
        let widest = placed.iter().map(|(_, (w, _))| *w).fold(0.0, f64::max);
        let total: f64 = placed.iter().map(|(_, (_, h))| *h).sum::<f64>()
            + PICTURE_GAP * (placed.len() - 1) as f64;
        // A single picture fits the view; pages run on downwards.
        let tall = if placed.len() == 1 {
            room.1 * INSERT_SHARE / total
        } else {
            f64::INFINITY
        };
        let fit = (room.0 * INSERT_SHARE / widest).min(tall).min(1.0);
        let center = at.map_or(visible.center(), |p| self.view.to_doc(p));
        let mut y = if placed.len() == 1 {
            center.y - total * fit / 2.0
        } else {
            (center.y - total * fit / 2.0).max(visible.y0 + PICTURE_GAP)
        };
        let mut images = Vec::new();
        for (name, (w, h)) in placed {
            let (width, height) = (w * fit, h * fit);
            images.push(Item::Image(Image {
                id: self.doc.alloc_id(),
                source: name,
                x: (center.x - width / 2.0).round(),
                y: y.round(),
                width,
                height,
                angle: 0.0,
            }));
            y += height + PICTURE_GAP * fit;
        }
        for image in &images {
            self.tiles
                .invalidate(TileLayer::Base, item_rect(image.as_ref()));
        }
        self.selection = images.iter().map(Item::id).collect();
        self.commit(Command::Add(images));
        self.tool = ToolMode::Lasso;
        self.redraw_overlay();
        true
    }

    pub(crate) fn render_picture(
        &self,
        id: StrokeId,
        pixmap: &mut Pixmap,
        vp: &Viewport,
        clip: Option<&tiny_skia::Mask>,
    ) {
        if let Some(image) = self.doc.image(id) {
            self.render_image(image, pixmap, vp, clip);
        }
    }

    fn render_image(
        &self,
        image: &Image,
        pixmap: &mut Pixmap,
        vp: &Viewport,
        clip: Option<&tiny_skia::Mask>,
    ) {
        let picture = self.pictures.get(&image.source);
        if let Some(picture) = picture.and_then(|p| p.picture(self.dark_pages)) {
            let (rect, turn) = item_box(ItemRef::Image(image));
            ductus_render::render_picture(pixmap, vp, picture, rect, turn, clip);
        }
    }

    pub(crate) fn overlay_bounds(&self) -> Option<Rect> {
        let pad = 4.0 / self.view.zoom;
        let lasso = match &self.gesture {
            Some(Gesture::Lasso { points }) => {
                union(points.iter().map(|p| Rect::from_points(*p, *p)))
            }
            _ => None,
        };
        let t = self.overlay_transform();
        let grips = self
            .frame_moved(t)
            .map(|f| f.inflate(10.0 / self.view.zoom, 10.0 / self.view.zoom));
        let parts = [
            self.active.as_ref().map(|a| a.bounds),
            lasso,
            self.mark,
            self.math_draft_bounds(),
            self.laser_bounds(),
            self.spacing_line().map(|line| line + t.translation()),
            grips,
        ];
        let parts = parts.into_iter().flatten();
        union(parts.chain(self.text_selection_lines())).map(|b| b.inflate(pad, pad))
    }

    pub(crate) fn render_overlay(&self, pixmap: &mut Pixmap, vp: &Viewport) {
        pixmap.fill(tiny_skia::Color::TRANSPARENT);
        self.render_mark(pixmap, vp);
        self.render_text_selection(pixmap, vp);
        let clip = ductus_render::ink_clip(pixmap, vp, &self.layout);
        let t = self.overlay_transform();
        if self.transforming() {
            for item in self.selected() {
                // Ink comes below; the frontend draws text.
                if matches!(item, ItemRef::Stroke(_) | ItemRef::Text(_)) {
                    continue;
                }
                match transformed(item, t) {
                    Item::Image(i) => self.render_image(&i, pixmap, vp, clip.as_ref()),
                    Item::Math(m) => {
                        let paths = math_paths(&m);
                        ductus_render::render_strokes(pixmap, vp, paths.iter(), clip.as_ref());
                    }
                    _ => {}
                }
            }
            // The cached outlines, moved: outlining every selected stroke per tile was too slow.
            let paths: Vec<&StrokePath> = self
                .selected_strokes()
                .filter_map(|s| self.paths.get(&s.id)?.built())
                .collect();
            ductus_render::render_layered(pixmap, vp, &paths, t, clip.as_ref());
        }
        ductus_render::render_strokes(pixmap, vp, self.active.iter(), clip.as_ref());
        self.render_math_draft(pixmap, vp);
        if let Some(Gesture::Lasso { points }) = &self.gesture {
            ductus_render::render_guide(pixmap, vp, points, false, SELECTION_COLOR);
        }
        if let Some(line) = self.spacing_line() {
            let y = line.center().y + t.translation().y;
            let ends = [Point::new(line.x0, y), Point::new(line.x1, y)];
            ductus_render::render_guide(pixmap, vp, &ends, false, SELECTION_COLOR);
        } else if let Some(b) = self.frame_moved(t) {
            let corners = corners(b);
            ductus_render::render_guide(pixmap, vp, &corners, true, SELECTION_COLOR);
            for corner in corners {
                ductus_render::render_handle(pixmap, vp, corner, SELECTION_COLOR);
            }
            // The rotation grip, on a short stem below the frame.
            let bottom = Point::new(b.center().x, b.y1);
            let turn = Point::new(b.center().x, b.y1 + ROTATE_GRIP / self.view.zoom);
            ductus_render::render_guide(pixmap, vp, &[bottom, turn], false, SELECTION_COLOR);
            ductus_render::render_handle(pixmap, vp, turn, SELECTION_COLOR);
        }
        self.render_laser(pixmap, vp);
    }
}
