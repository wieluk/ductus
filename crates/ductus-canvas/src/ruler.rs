//! A straightedge that stays put on the screen; strokes begun at its edge follow it.

use crate::{Canvas, Sample};
use kurbo::{Point, Vec2};

/// How close to an edge a stroke starts to follow it, in screen pixels.
const REACH: f64 = 14.0;

/// In screen pixels, its angle in radians.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ruler {
    pub center: Point,
    pub angle: f64,
    pub length: f64,
    pub width: f64,
}

/// A line for the ink's middle, just off the ruler.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Edge {
    at: Point,
    direction: Vec2,
}

impl Ruler {
    pub(crate) fn edge_near(&self, p: Point, half_line: f64) -> Option<Edge> {
        let direction = Vec2::from_angle(self.angle);
        let normal = Vec2::new(-direction.y, direction.x);
        let d = p - self.center;
        let across = d.dot(normal);
        let side = if across < 0.0 { -1.0 } else { 1.0 };
        let near = (across.abs() - self.width / 2.0).abs() <= REACH;
        (near && d.dot(direction).abs() <= self.length / 2.0).then(|| Edge {
            at: self.center + normal * side * (self.width / 2.0 + half_line),
            direction,
        })
    }
}

impl Edge {
    pub(crate) fn along(&self, s: Sample) -> Sample {
        let p = self.at + self.direction * (Point::new(s.x, s.y) - self.at).dot(self.direction);
        Sample {
            x: p.x,
            y: p.y,
            ..s
        }
    }
}

impl Canvas {
    pub fn set_ruler(&mut self, ruler: Option<Ruler>) {
        self.ruler = ruler;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Device, ToolMode};

    fn wobbly(c: &mut Canvas, y: f64) -> Vec<f64> {
        let at = |i: u32| {
            Sample::at(
                100.0 + f64::from(i) * 5.0,
                y + 6.0 * (f64::from(i) * 0.7).sin(),
                i * 8,
            )
        };
        assert!(c.pointer_down(Device::Mouse, at(0), None));
        for i in 1..40 {
            c.pointer_move(&[at(i)]);
        }
        c.pointer_up();
        let stroke = c.document().strokes().last().unwrap();
        stroke.points.iter().map(|p| p.y).collect()
    }

    #[test]
    fn a_stroke_begun_at_the_edge_is_straight() {
        let mut c = Canvas::new();
        c.set_viewport(800.0, 600.0, 1.0);
        c.set_ruler(Some(Ruler {
            center: Point::new(300.0, 300.0),
            angle: 0.0,
            length: 500.0,
            width: 60.0,
        }));
        let edge = wobbly(&mut c, 335.0);
        assert!(edge.iter().all(|y| (y - edge[0]).abs() < 1e-6), "{edge:?}");
        // The ink touches the ruler: its middle is half a line off the edge at y = 330.
        let expected = c.view().to_doc(Point::new(0.0, 330.0)).y + c.pen().width / 2.0;
        assert!((edge[0] - expected).abs() < 1e-6);

        let free = wobbly(&mut c, 420.0);
        assert!(free.iter().any(|y| (y - free[0]).abs() > 3.0));
        c.set_tool(ToolMode::Eraser);
        c.pointer_down(Device::Mouse, Sample::at(300.0, 335.0, 0), None);
        assert!(c.guide.is_none(), "the eraser ignores it");
    }
}
