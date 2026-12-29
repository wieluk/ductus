//! Ink that knows when it was written: marked while the page is recorded, and shown again as it
//! came about while the recording plays.

use crate::{Canvas, Outline, TileLayer, on_page};
use ductus_core::{Command, Document, ItemRef, Moment, StrokeId};
use ductus_ink::item_rect;
use ductus_render::StrokePath;
use kurbo::{Point, Rect, Vec2};
use std::collections::HashMap;
use std::time::Instant;

/// The frontend tells the time several times a second; without news the clock stops here.
const CLOCK_REACH: u32 = 1000;

/// How far the recording being made is.
#[derive(Clone, Copy)]
pub(crate) struct Clock {
    at: Moment,
    told: Instant,
}

/// The page as it was at a moment of a recording.
pub(crate) struct Replay {
    at: Moment,
    /// Strokes that were being written then, as far as they were.
    partial: HashMap<StrokeId, Outline>,
}

/// How many of an item's points were there; of a box, one or none.
const WHOLE: usize = usize::MAX;

fn there(item: ItemRef, written: Moment, at: Moment) -> usize {
    if written > at {
        return 0;
    }
    match item {
        ItemRef::Stroke(s) if written.recording == at.recording => {
            let start = s.points.first().map_or(0, |p| p.t);
            let since = at.ms - written.ms;
            let count = s
                .points
                .partition_point(|p| p.t.wrapping_sub(start) <= since);
            if count < s.points.len() { count } else { WHOLE }
        }
        _ => WHOLE,
    }
}

pub(crate) fn is_later(doc: &Document, replay: Option<&Replay>, id: StrokeId) -> bool {
    let written = doc.moment(id);
    replay.zip(written).is_some_and(|(r, w)| w > r.at)
}

impl Canvas {
    /// While the page is recorded: how far the recording is. None between recordings.
    pub fn set_recording_time(&mut self, at: Option<Moment>) {
        self.clock = at.map(|at| Clock {
            at,
            told: Instant::now(),
        });
    }

    pub(crate) fn now(&self) -> Option<Moment> {
        let Clock { at, told } = self.clock?;
        let since = told.elapsed().as_millis().min(CLOCK_REACH.into()) as u32;
        Some(Moment {
            ms: at.ms.saturating_add(since),
            ..at
        })
    }

    /// A text box or formula is being started: it belongs to what is said now.
    pub fn begin_typing(&mut self) {
        self.typing_since = self.now();
    }

    /// Marks what a step added, unless it knows its time already.
    pub(crate) fn mark_added(&mut self, cmd: &Command) {
        let Some(now) = self.now() else {
            return;
        };
        match cmd {
            Command::Add(items) => {
                for item in items {
                    if self.doc.moment(item.id()).is_none() {
                        self.doc.set_moment(item.id(), Some(now));
                    }
                }
            }
            Command::Batch(steps) => steps.iter().for_each(|step| self.mark_added(step)),
            _ => {}
        }
    }

    pub fn replaying(&self) -> bool {
        self.replay.is_some()
    }

    /// Shows the page as it was at that moment, or whole again.
    pub fn set_replay(&mut self, at: Option<Moment>) {
        let before = self.replay.take().map(|r| r.at);
        if before == at {
            self.replay = at.map(|at| self.replay_at(at));
            return;
        }
        for item in self.doc.unordered() {
            let Some(written) = self.doc.moment(item.id()) else {
                continue;
            };
            let count = |at: Option<Moment>| at.map_or(WHOLE, |at| there(item, written, at));
            if count(before) != count(at) {
                let bounds = match self.paths.get(&item.id()) {
                    Some(outline) => outline.bounds(),
                    None => item_rect(item),
                };
                self.tiles
                    .invalidate(TileLayer::Base, bounds.inflate(2.0, 2.0));
            }
        }
        self.replay = at.map(|at| self.replay_at(at));
        self.redraw_overlay();
    }

    fn replay_at(&self, at: Moment) -> Replay {
        let strokes = self.doc.strokes().iter();
        let partial = strokes.filter_map(|s| {
            let count = there(ItemRef::Stroke(s), self.doc.moment(s.id)?, at);
            let some = (1..s.points.len()).contains(&count);
            let path = some.then(|| StrokePath::from_points(&s.points[..count], &s.style))?;
            Some((s.id, Outline::Built(on_page(path, self.dark_pages))))
        });
        Replay {
            at,
            partial: partial.collect(),
        }
    }

    /// Written after the moment shown.
    pub(crate) fn is_later(&self, id: StrokeId) -> bool {
        is_later(&self.doc, self.replay.as_ref(), id)
    }

    /// Everything on the page that shows.
    pub(crate) fn shown(&self) -> impl Iterator<Item = ItemRef<'_>> {
        self.doc.unordered().filter(|i| !self.is_later(i.id()))
    }

    /// A stroke's outline as far as it was written.
    pub(crate) fn outline(&self, id: StrokeId) -> Option<&StrokePath> {
        let partial = self.replay.as_ref().and_then(|r| r.partial.get(&id));
        partial.or_else(|| self.paths.get(&id))?.built()
    }

    /// Scrolls to what was being written then, if it is out of sight; true if it was.
    pub fn follow_replay(&mut self) -> bool {
        let Some(place) = self.written_last() else {
            return false;
        };
        let visible = self.view.visible_doc_rect();
        let (w, h) = (visible.width(), visible.height());
        let within = |low: f64, high: f64, first: f64, size: f64| {
            low >= first + size * 0.05 && high <= first + size * 0.85
        };
        let mut shift = Vec2::ZERO;
        // What is wider than the window is followed by its end.
        if !within(place.x1.min(place.x0 + w * 0.5), place.x1, visible.x0, w) {
            shift.x = visible.x0 + w * 0.5 - place.x1;
        }
        if !within(place.y0, place.y1.min(place.y0 + h * 0.5), visible.y0, h) {
            shift.y = visible.y0 + h * 0.3 - place.y0;
        }
        if shift == Vec2::ZERO {
            return false;
        }
        let z = self.view.zoom;
        self.view.offset += Vec2::new((shift.x * z).round(), (shift.y * z).round());
        true
    }

    /// Where the pen was, or the box last added.
    fn written_last(&self) -> Option<Rect> {
        let at = self.replay.as_ref()?.at;
        let written = self.doc.unordered().filter_map(|i| {
            let moment = self.doc.moment(i.id())?;
            (moment.recording == at.recording && moment <= at).then_some((moment, i))
        });
        let (moment, item) = written.max_by_key(|(moment, _)| *moment)?;
        Some(match item {
            ItemRef::Stroke(s) => {
                let count = there(item, moment, at).clamp(1, s.points.len());
                let p = s.points[count - 1];
                Rect::from_center_size((p.x, p.y), (s.style.width, s.style.width))
            }
            _ => item_rect(item),
        })
    }

    /// When what is at `at` was written, to hear what was said then.
    pub fn moment_at(&self, at: Point) -> Option<Moment> {
        let id = self.item_at(at)?;
        let moment = self.doc.moment(id)?;
        let Some(stroke) = self.doc.stroke(id) else {
            return Some(moment);
        };
        let start = stroke.points.first()?.t;
        let away = |x: f64, y: f64| (Point::new(x, y) - at).hypot2();
        let nearest = stroke.points.iter().min_by(|a, b| {
            let (a, b) = (away(a.x, a.y), away(b.x, b.y));
            a.total_cmp(&b)
        })?;
        Some(Moment {
            ms: moment.ms.saturating_add(nearest.t.wrapping_sub(start)),
            ..moment
        })
    }

    /// Of what was written during any of the recordings, to know that there are some.
    pub fn moments(&self) -> impl Iterator<Item = Moment> + '_ {
        let items = self.doc.unordered();
        items.filter_map(|i| self.doc.moment(i.id()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Device, Sample, ToolMode};

    const RECORDING: u64 = 20_261_229_094_500;

    fn at(ms: u32) -> Option<Moment> {
        Some(Moment {
            recording: RECORDING,
            ms,
        })
    }

    fn canvas() -> Canvas {
        let mut c = Canvas::new();
        c.set_viewport(800.0, 600.0, 1.0);
        c
    }

    /// Half a second of writing to the right.
    fn write(c: &mut Canvas, y: f64) {
        let sample = |i: u32| Sample {
            x: 100.0 + f64::from(i) * 4.0,
            y,
            pressure: Some(0.7),
            tilt_x: 0.0,
            tilt_y: 0.0,
            time_ms: 7000 + i * 10,
        };
        c.pointer_down(Device::Pen, sample(0), None);
        let samples: Vec<Sample> = (1..=50).map(sample).collect();
        c.pointer_move(&samples);
        c.pointer_up();
    }

    /// Dark pixels along a line on the screen, 100 to 300 across.
    fn ink(c: &mut Canvas, y: f64) -> usize {
        c.frame();
        let size = f64::from(crate::TILE_SIZE);
        (100..=300)
            .filter(|&x| {
                let (x, y) = (f64::from(x) - c.view.offset.x, y - c.view.offset.y);
                let key = crate::TileKey {
                    layer: TileLayer::Base,
                    x: (x / size).floor() as i32,
                    y: (y / size).floor() as i32,
                };
                let (px, py) = (x.rem_euclid(size) as usize, y.rem_euclid(size) as usize);
                let pixels = c.tile_pixels(key).expect("it shows");
                pixels[(py * size as usize + px) * 4 + 1] < 128
            })
            .count()
    }

    #[test]
    fn ink_appears_as_it_was_written() {
        let mut c = canvas();
        write(&mut c, 50.0);
        c.set_recording_time(at(1000));
        write(&mut c, 100.0);
        c.set_recording_time(at(60_000));
        write(&mut c, 150.0);
        c.set_recording_time(None);
        write(&mut c, 200.0);
        let moments: Vec<u32> = c.moments().map(|m| m.ms).collect();
        assert_eq!(moments.len(), 2);
        assert!((1000..1200).contains(&moments[0]), "{moments:?}");

        let mut shown = |ms: Option<u32>| {
            c.set_replay(ms.and_then(at));
            [50.0, 100.0, 150.0, 200.0].map(|y| ink(&mut c, y))
        };
        let whole = shown(None);
        assert!(whole.iter().all(|&n| n > 190), "{whole:?}");
        // What wasn't written during the recording is always there.
        assert_eq!(shown(Some(0)), [whole[0], 0, 0, whole[3]]);
        let half = shown(Some(moments[0] + 250));
        assert!((90..120).contains(&half[1]), "{half:?}");
        assert_eq!(half[2], 0);
        assert_eq!(shown(Some(30_000)), [whole[0], whole[1], 0, whole[3]]);
        assert_eq!(shown(Some(61_000)), whole);
        // Back in time as well.
        assert_eq!(shown(Some(500))[1..3], [0, 0]);
        // In an earlier recording, a later one's ink isn't there yet.
        c.set_replay(Some(Moment {
            recording: RECORDING - 1,
            ms: 90_000,
        }));
        assert_eq!(ink(&mut c, 100.0), 0);
        c.set_replay(None);
        assert_eq!(ink(&mut c, 100.0), whole[1]);
    }

    #[test]
    fn what_does_not_show_is_left_alone() {
        let mut c = canvas();
        c.set_recording_time(at(1000));
        write(&mut c, 100.0);
        c.set_recording_time(at(60_000));
        c.begin_typing();
        c.set_recording_time(at(70_000));
        c.add_text(100.0, 200.0, 200.0, 30.0, "later").unwrap();
        c.set_recording_time(None);
        assert_eq!(c.moments().map(|m| m.ms).max(), Some(60_000));

        c.set_replay(at(500));
        assert!(c.text_views().is_empty());
        assert!(c.text_at(Point::new(150.0, 210.0)).is_none());
        c.select_all();
        assert_eq!(c.selection_count(), 0);
        for whole_strokes in [false, true] {
            c.set_eraser_mode(match whole_strokes {
                true => crate::EraserMode::Stroke,
                false => crate::EraserMode::Partial,
            });
            c.set_tool(ToolMode::Eraser);
            write(&mut c, 100.0);
        }
        assert_eq!(c.document().strokes().len(), 1);
        c.set_replay(at(30_000));
        c.select_all();
        assert_eq!(c.selection_count(), 1);
        c.set_replay(None);
        assert_eq!(c.text_views().len(), 1);
    }

    #[test]
    fn tapped_ink_tells_when_it_was_written() {
        let mut c = canvas();
        c.set_recording_time(at(5000));
        write(&mut c, 100.0);
        c.set_recording_time(None);
        let start = c.moments().next().unwrap().ms;
        let ms = c
            .moment_at(c.view().to_doc(Point::new(200.0, 101.0)))
            .unwrap()
            .ms;
        assert!((200..300).contains(&(ms - start)), "{}", ms - start);
        assert!(c.moment_at(Point::new(200.0, 300.0)).is_none());
        // Undone and done again it still knows.
        c.undo();
        c.redo();
        assert_eq!(c.moments().next().unwrap().ms, start);
    }

    #[test]
    fn the_view_follows_the_pen() {
        let mut c = canvas();
        c.set_recording_time(at(1000));
        write(&mut c, 100.0);
        c.set_recording_time(at(60_000));
        c.pan_by(0.0, -2000.0);
        write(&mut c, 100.0);
        c.set_recording_time(None);
        c.pan_by(0.0, 2000.0);
        c.set_replay(at(3000));
        assert!(!c.follow_replay(), "it is in view");
        c.set_replay(at(60_200));
        assert!(c.follow_replay());
        assert!(!c.follow_replay());
        let shown = c.view().visible_doc_rect();
        assert!((shown.y0..shown.y1).contains(&2100.0), "{shown:?}");
    }
}
