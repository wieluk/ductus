//! The laser pointer: lines over the page that fade away and are never part of it.

use crate::{Canvas, Gesture, TileLayer};
use ductus_ink::Sample;
use ductus_render::{LASER_WIDTH, Viewport};
use kurbo::{Point, Rect};
use tiny_skia::Pixmap;

/// Lines drawn before the last ones are gone stay with them, so a word can be written.
#[derive(Default)]
pub(crate) struct Laser {
    lines: Vec<Vec<Point>>,
    strength: f32,
}

impl Canvas {
    pub(crate) fn begin_laser(&mut self) -> Gesture {
        self.laser.strength = 1.0;
        self.laser.lines.push(Vec::new());
        self.redraw_overlay();
        Gesture::Pointing
    }

    pub(crate) fn move_laser(&mut self, samples: &[Sample]) {
        let Some(line) = self.laser.lines.last_mut() else {
            return;
        };
        let reach = LASER_WIDTH / self.view.zoom;
        // The curve through the last points still changes.
        let from = line.len().saturating_sub(2);
        line.extend(samples.iter().map(Sample::pos));
        if let Some(dirty) = bounds(&line[from..]) {
            self.tiles
                .invalidate(TileLayer::Overlay, dirty.inflate(reach, reach));
        }
    }

    pub(crate) fn drop_laser_line(&mut self) {
        self.laser.lines.pop();
    }

    pub fn laser_shown(&self) -> bool {
        !self.laser.lines.is_empty()
    }

    /// From 1 down to 0, when it is gone; one being drawn stays bright.
    pub fn set_laser_strength(&mut self, strength: f32) {
        if !self.laser_shown() || matches!(self.gesture, Some(Gesture::Pointing)) {
            return;
        }
        self.laser.strength = strength;
        if strength <= 0.0 {
            self.laser.lines.clear();
        }
        self.redraw_overlay();
    }

    pub(crate) fn laser_bounds(&self) -> Option<Rect> {
        let reach = LASER_WIDTH / self.view.zoom;
        let lines = self.laser.lines.iter().filter_map(|line| bounds(line));
        crate::union(lines).map(|b| b.inflate(reach, reach))
    }

    pub(crate) fn render_laser(&self, pixmap: &mut Pixmap, vp: &Viewport) {
        let width = vp.scale / self.view.zoom;
        ductus_render::render_laser(pixmap, vp, &self.laser.lines, width, self.laser.strength);
    }
}

fn bounds(line: &[Point]) -> Option<Rect> {
    crate::union(line.iter().map(|p| Rect::from_points(*p, *p)))
}

#[cfg(test)]
mod tests {
    use crate::tests::{canvas_for_tests, drag, shot};
    use crate::{Canvas, Sample, ToolMode};

    /// Red pixels on a line drawn from 60 to 160, 100 down.
    fn red(c: &mut Canvas) -> usize {
        let p = shot(c);
        let at = |x: &u32| p.pixel(*x, 100).unwrap();
        (60..160)
            .filter(|x| at(x).red() > 200 && at(x).blue() < 180)
            .count()
    }

    #[test]
    fn the_laser_fades_and_leaves_nothing_behind() {
        let mut c = canvas_for_tests();
        c.set_tool(ToolMode::Laser);
        let revision = c.revision();
        drag(&mut c, (60.0, 100.0), (160.0, 100.0));
        assert!(red(&mut c) > 90);
        // Another line brings the first back to full strength.
        c.set_laser_strength(0.1);
        assert_eq!(red(&mut c), 0);
        drag(&mut c, (60.0, 200.0), (160.0, 200.0));
        assert!(red(&mut c) > 90);
        c.set_laser_strength(0.0);
        assert!(!c.laser_shown());
        assert_eq!(red(&mut c), 0);
        assert_eq!((c.revision(), c.can_undo()), (revision, false));
        assert!(c.document().strokes().is_empty());
    }

    #[test]
    fn a_line_being_drawn_does_not_fade() {
        let mut c = canvas_for_tests();
        c.set_tool(ToolMode::Laser);
        c.pointer_down(crate::Device::Pen, Sample::at(60.0, 100.0, 0), None);
        c.set_laser_strength(0.0);
        assert!(c.laser_shown());
        c.pointer_cancel();
        assert!(!c.laser_shown());
    }
}
