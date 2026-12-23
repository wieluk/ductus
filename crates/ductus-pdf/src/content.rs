//! Content streams, written as text.

use ductus_core::{Image, ItemRef, Rgba};
use kurbo::{Affine, BezPath, PathEl, Point, Rect};
use std::fmt::Write as _;

/// At most three decimals.
fn push_number(out: &mut String, v: f64) {
    let start = out.len();
    let _ = write!(out, "{v:.3}");
    out.truncate(out.trim_end_matches('0').trim_end_matches('.').len());
    if out[start..] == *"-0" {
        out.replace_range(start.., "0");
    }
}

/// The numbers with spaces between them.
pub(crate) fn numbers(values: &[f64]) -> String {
    let mut out = String::new();
    for &v in values {
        push_number(&mut out, v);
        out.push(' ');
    }
    out.pop();
    out
}

/// An operator after its numbers.
pub(crate) fn op(out: &mut String, values: &[f64], name: &str) {
    for &v in values {
        push_number(out, v);
        out.push(' ');
    }
    out.push_str(name);
    out.push('\n');
}

pub(crate) fn rgb(c: Rgba) -> [f64; 3] {
    [c.r, c.g, c.b].map(f64::from)
}

pub(crate) fn rect(out: &mut String, r: Rect) {
    op(out, &[r.x0, r.y0, r.width(), r.height()], "re");
}

/// A filled path.
pub(crate) fn fill(out: &mut String, path: &BezPath, color: Rgba) {
    op(out, &rgb(color), "rg");
    let mut current = Point::ZERO;
    for el in path.elements() {
        match *el {
            PathEl::MoveTo(a) => op(out, &[a.x, a.y], "m"),
            PathEl::LineTo(a) => op(out, &[a.x, a.y], "l"),
            // PDF has cubic curves only.
            PathEl::QuadTo(q, a) => {
                let (b, c) = (current.lerp(q, 2.0 / 3.0), a.lerp(q, 2.0 / 3.0));
                op(out, &[b.x, b.y, c.x, c.y, a.x, a.y], "c");
            }
            PathEl::CurveTo(b, c, a) => op(out, &[b.x, b.y, c.x, c.y, a.x, a.y], "c"),
            PathEl::ClosePath => op(out, &[], "h"),
        }
        current = el.end_point().unwrap_or(current);
    }
    op(out, &[], "f");
}

/// Draws an XObject.
pub(crate) fn draw(out: &mut String, name: &str, at: Affine) {
    op(out, &[], "q");
    op(out, &at.as_coeffs(), "cm");
    let _ = writeln!(out, "/{name} Do\nQ");
}

/// Puts an image, a unit square with y up, where the picture lies, with y down.
pub(crate) fn picture_at(picture: &Image) -> Affine {
    let (rect, turn) = ductus_ink::item_box(ItemRef::Image(picture));
    turn * Affine::new([rect.width(), 0.0, 0.0, -rect.height(), rect.x0, rect.y1])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_short() {
        assert_eq!(
            numbers(&[10.0, -0.0001, 0.5, 100.0, 1.23456]),
            "10 0 0.5 100 1.235"
        );
    }
}
