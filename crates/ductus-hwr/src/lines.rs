//! Lines come from the ink's geometry, not image analysis.

use ductus_core::{Rgba, Stroke, Tool};
use ductus_render::{StrokePath, Viewport};
use kurbo::{Point, Rect};
use tiny_skia::Pixmap;

#[derive(Debug, Clone, PartialEq)]
pub struct InkLine {
    pub strokes: Vec<usize>,
    pub rect: Rect,
    pub key: String,
}

/// How far apart, in letter heights, ink still belongs to one line.
mod reach {
    /// Between two words. Wider gaps separate columns.
    pub const GAP: f64 = 4.0;
    /// A line's height beside a stroke comes from the ink this near to it, so lines may slope.
    pub const BESIDE: f64 = 3.0;
    /// Between the heights of a stroke and its line.
    pub const STROKE: f64 = 0.7;
    /// Between the heights of two pieces of a line, where they meet.
    pub const PIECE: f64 = 1.2;
    /// Pieces that lie above each other for longer than this are lines of their own.
    pub const ROW: f64 = 2.0;
    /// So do pieces that lie above each other for this share of the longer one, unless one is flat.
    pub const ROW_SHARE: f64 = 0.3;
    /// From a line up to its accents and quotes, and down to its commas.
    pub const ABOVE: f64 = 1.6;
    pub const BELOW: f64 = 0.8;
    /// Marks smaller than this are dots, accents and punctuation.
    pub const SMALL: f64 = 0.4;
}

struct Mark {
    index: usize,
    rect: Rect,
    /// The mean height of its ink. Unlike the middle of its box, a long tail moves it little.
    level: f64,
    length: f64,
}

impl Mark {
    fn new(index: usize, stroke: &Stroke) -> Self {
        let first = &stroke.points[0];
        // A dot counts as a unit of ink.
        let (sum, length) = stroke
            .points
            .windows(2)
            .map(|p| {
                (
                    (p[0].y + p[1].y) / 2.0,
                    (p[1].x - p[0].x).hypot(p[1].y - p[0].y),
                )
            })
            .fold((first.y, 1.0), |(sum, length), (y, piece)| {
                (sum + y * piece, length + piece)
            });
        Self {
            index,
            rect: ductus_ink::bounds(stroke),
            level: sum / length,
            length,
        }
    }
}

fn horizontal_gap(a: Rect, b: Rect) -> f64 {
    (b.x0 - a.x1).max(a.x0 - b.x1).max(0.0)
}

fn vertical_gap(a: Rect, b: Rect) -> f64 {
    (b.y0 - a.y1).max(a.y0 - b.y1).max(0.0)
}

struct Group {
    marks: Vec<usize>,
    rect: Rect,
}

impl Group {
    fn new(mark: usize, rect: Rect) -> Self {
        Self {
            marks: vec![mark],
            rect,
        }
    }

    fn add(&mut self, marks: &[usize], rect: Rect) {
        self.marks.extend(marks);
        self.rect = self.rect.union(rect);
    }

    /// The height of the line's writing beside `rect`; none when that is too far to the side.
    fn level_beside(&self, marks: &[Mark], rect: Rect, letter: f64) -> Option<f64> {
        let gap = |m: usize| horizontal_gap(marks[m].rect, rect);
        let nearest = self.marks.iter().map(|&m| gap(m)).min_by(f64::total_cmp)?;
        if nearest >= reach::GAP * letter {
            return None;
        }
        let beside = self.marks.iter().map(|&m| (gap(m), &marks[m]));
        let (sum, length) = beside
            .filter(|(gap, _)| *gap <= nearest + reach::BESIDE * letter)
            .fold((0.0, 0.0), |(sum, length), (_, m)| {
                (sum + m.level * m.length, length + m.length)
            });
        Some(sum / length)
    }

    /// The height of the writing where the line begins.
    fn start(&self, marks: &[Mark], letter: f64) -> f64 {
        let near = self.marks.iter().map(|&m| &marks[m]);
        let (sum, length) = near
            .filter(|m| m.rect.x0 <= self.rect.x0 + letter)
            .fold((0.0, 0.0), |(sum, length), m| {
                (sum + m.level * m.length, length + m.length)
            });
        sum / length
    }

    /// How far off `other` goes on where this piece of a line ends; none when it doesn't.
    fn step_to(&self, other: &Self, marks: &[Mark], letter: f64) -> Option<f64> {
        let most = reach::PIECE * letter;
        if vertical_gap(self.rect, other.rect) >= most
            || horizontal_gap(self.rect, other.rect) >= reach::GAP * letter
        {
            return None;
        }
        let shared = self.rect.x1.min(other.rect.x1) - self.rect.x0.max(other.rect.x0);
        let longer = self.rect.width().max(other.rect.width());
        let flatter = self.rect.height().min(other.rect.height());
        // Two rows of writing, not a word and the crosses of its t's above it.
        let rows = shared > reach::ROW * letter
            || (shared > reach::ROW_SHARE * longer && flatter >= reach::SMALL * letter);
        let most = if rows { reach::STROKE * letter } else { most };
        let here = self.level_beside(marks, other.rect, letter)?;
        let there = other.level_beside(marks, self.rect, letter)?;
        Some((here - there).abs()).filter(|step| *step < most)
    }
}

/// Joins the pieces of a line, those that fit best first.
fn join_pieces(lines: &mut Vec<Group>, marks: &[Mark], letter: f64) {
    let step = |lines: &[Group], i: usize, j: usize| {
        let step = lines[i].step_to(&lines[j], marks, letter)?;
        Some((step, i.min(j), i.max(j)))
    };
    let mut steps: Vec<(f64, usize, usize)> = (0..lines.len())
        .flat_map(|i| (i + 1..lines.len()).map(move |j| (i, j)))
        .filter_map(|(i, j)| step(lines, i, j))
        .collect();
    while let Some(&(_, i, j)) = steps.iter().min_by(|a, b| a.0.total_cmp(&b.0)) {
        let piece = std::mem::replace(&mut lines[j], Group::new(0, Rect::ZERO));
        lines[j].marks.clear();
        lines[i].add(&piece.marks, piece.rect);
        steps.retain(|s| ![s.1, s.2].iter().any(|k| *k == i || *k == j));
        let others = (0..lines.len()).filter(|&k| k != i && !lines[k].marks.is_empty());
        steps.extend(others.filter_map(|k| step(lines, i, k)));
    }
    lines.retain(|l| !l.marks.is_empty());
}

/// Strokes join the line whose writing beside them is level with them, so that lines may slope
/// and touch. Small marks (i-dots, accents, punctuation) join the line they sit on.
pub fn find_lines(strokes: &[Stroke]) -> Vec<InkLine> {
    let mut marks: Vec<Mark> = strokes
        .iter()
        .enumerate()
        .filter(|(_, s)| s.style.tool == Tool::Pen && !s.points.is_empty())
        .map(|(i, s)| Mark::new(i, s))
        .collect();
    if marks.is_empty() {
        return Vec::new();
    }
    marks.sort_by(|a, b| a.rect.x0.total_cmp(&b.rect.x0));
    let mut heights: Vec<f64> = marks.iter().map(|m| m.rect.height()).collect();
    heights.sort_by(f64::total_cmp);
    // Tall letters: the middle would depend on how many dots and dashes there are.
    let letter = heights[heights.len() * 3 / 4].max(8.0);

    let (small, letters): (Vec<usize>, Vec<usize>) = (0..marks.len()).partition(|&m| {
        let r = marks[m].rect;
        r.height() < letter * reach::SMALL && r.width() < letter
    });
    let mut lines: Vec<Group> = Vec::new();
    let place = |m: usize, above: f64, below: f64, lines: &mut Vec<Group>| {
        let Mark { rect, level, .. } = marks[m];
        // How far off the line's height, as a share of what is allowed on that side.
        let best = lines
            .iter_mut()
            .filter(|l| {
                horizontal_gap(l.rect, rect) < reach::GAP * letter
                    && level > l.rect.y0 - above * letter
                    && level < l.rect.y1 + below * letter
            })
            .filter_map(|l| {
                let off = (level - l.level_beside(&marks, rect, letter)?) / letter;
                let off = if off < 0.0 { -off / above } else { off / below };
                (off < 1.0).then_some((off, l))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0));
        match best {
            Some((_, line)) => line.add(&[m], rect),
            None => lines.push(Group::new(m, rect)),
        }
    };
    for m in letters {
        place(m, reach::STROKE, reach::STROKE, &mut lines);
    }
    join_pieces(&mut lines, &marks, letter);
    for m in small {
        place(m, reach::ABOVE, reach::BELOW, &mut lines);
    }
    // Not by the top of the box: a drawing beside a line would lift it above the others.
    let mut lines: Vec<(f64, Group)> = lines
        .into_iter()
        .map(|line| ((line.start(&marks, letter) / letter).floor(), line))
        .collect();
    lines.sort_by(|(a, l), (b, m)| a.total_cmp(b).then(l.rect.x0.total_cmp(&m.rect.x0)));
    lines
        .into_iter()
        .map(|(_, mut line)| {
            // From left to right, as `marks` are.
            line.marks.sort_unstable();
            let indices: Vec<usize> = line.marks.iter().map(|&m| marks[m].index).collect();
            InkLine {
                key: line_key(strokes, &indices),
                strokes: indices,
                rect: line.rect,
            }
        })
        .collect()
}

/// Over rounded points, so the key survives saving but changes with the ink. `indices` from left to
/// right.
fn line_key(strokes: &[Stroke], indices: &[usize]) -> String {
    let values = indices.iter().flat_map(|&i| rounded(&strokes[i]));
    format!(
        "{:016x}",
        ductus_core::fnv1a(values.flat_map(i64::to_le_bytes))
    )
}

/// The key of a line with exactly these strokes, however they are grouped now.
pub fn key_of(strokes: &[Stroke], indices: &[usize]) -> String {
    let left = |&i: &usize| ductus_ink::bounds(&strokes[i]).x0;
    let mut indices = indices.to_vec();
    indices.sort_by(|a, b| left(a).total_cmp(&left(b)).then(a.cmp(b)));
    line_key(strokes, &indices)
}

/// The same for a stroke, seen from `origin`, as long as it isn't changed. Also after saving in a
/// file that keeps `steps` per unit.
pub fn stroke_key(stroke: &Stroke, origin: (f64, f64), steps: f64) -> u64 {
    let points = stroke.points.iter();
    let values = points.flat_map(|p| [p.x - origin.0, p.y - origin.1]);
    let values = values.map(|v| (v * steps).round() as i64);
    ductus_core::fnv1a(values.flat_map(i64::to_le_bytes))
}

/// In halves of a unit. Files keep hundredths, so those come first: 1.249 is saved as 1.25, which
/// is nearer to the next half.
fn rounded(stroke: &Stroke) -> impl Iterator<Item = i64> + '_ {
    let half = |v: f64| ((v * 100.0).round() / 100.0 * 2.0).round() as i64;
    let points = stroke.points.iter();
    points.flat_map(move |p| [half(p.x), half(p.y)]).chain([-1])
}

pub fn line_png(strokes: &[Stroke], line: &InkLine, height: u32) -> Option<Vec<u8>> {
    let scale = (f64::from(height) / line.rect.height().max(1.0)).clamp(0.25, 4.0);
    render(
        strokes,
        &line.strokes,
        line.rect,
        scale,
        f64::from(height) * 0.25,
        0.0,
    )
}

/// The thinnest pen formulas are drawn with, as a share of the longer side: 2.25 of the 448 pixels
/// the reader scales it to. It misses parts of thinner lines.
const FORMULA_PEN: f64 = 2.25 / 448.0;

/// The strokes as one image whose longer side is about `side` pixels (formulas). Hairlines are
/// drawn thicker; thicker pens stay as they are, so that strokes close together stay apart.
pub fn ink_png(strokes: &[Stroke], indices: &[usize], side: u32) -> Option<Vec<u8>> {
    let rect = indices
        .iter()
        .map(|&i| ductus_ink::bounds(&strokes[i]))
        .reduce(|a, b| a.union(b))?;
    let longer = rect.width().max(rect.height()).max(1.0);
    let thinnest = FORMULA_PEN * longer;
    let scale = (f64::from(side) / longer).min(4.0);
    render(
        strokes,
        indices,
        rect,
        scale,
        f64::from(side) * 0.05,
        thinnest,
    )
}

/// The strokes in `rect` with pens at least `thinnest` wide.
fn render(
    strokes: &[Stroke],
    indices: &[usize],
    rect: Rect,
    scale: f64,
    pad: f64,
    thinnest: f64,
) -> Option<Vec<u8>> {
    let width = (rect.width() * scale + 2.0 * pad).ceil() as u32;
    let height = (rect.height() * scale + 2.0 * pad).ceil() as u32;
    let mut pixmap = Pixmap::new(width.clamp(1, 8192), height.clamp(1, 4096))?;
    pixmap.fill(tiny_skia::Color::WHITE);
    let vp = Viewport {
        origin: Point::new(rect.x0 - pad / scale, rect.y0 - pad / scale),
        scale,
    };
    let black = Rgba::rgb(0.0, 0.0, 0.0);
    let paths: Vec<StrokePath> = indices
        .iter()
        .filter_map(|&i| {
            let mut style = strokes[i].style;
            // The formula reader needs the path the pen followed. Leave
            // separate dots separate and keep the original ink untouched.
            if thinnest > 0.0 {
                style.pattern = ductus_core::LinePattern::Solid;
            }
            style.width = style.width.max(thinnest);
            StrokePath::fill(&ductus_ink::outline(&strokes[i].points, &style), black)
        })
        .collect();
    ductus_render::render_strokes(&mut pixmap, &vp, paths.iter(), None);
    pixmap.encode_png().ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use ductus_core::{InkPoint, StrokeId, StrokeStyle};

    fn letter(x: f64, y: f64, h: f64) -> Stroke {
        Stroke {
            id: StrokeId(0),
            style: StrokeStyle::default(),
            points: (0..6)
                .map(|i| {
                    let down = if i % 2 == 0 { 0.0 } else { h };
                    InkPoint::at(x + f64::from(i) * h * 0.15, y + down)
                })
                .collect(),
        }
    }

    fn dot(x: f64, y: f64) -> Stroke {
        Stroke {
            points: vec![letter(x, y, 1.0).points[0]],
            ..letter(x, y, 1.0)
        }
    }

    #[test]
    fn letters_group_into_lines_with_their_dots() {
        let mut strokes = Vec::new();
        for i in 0..5 {
            strokes.push(letter(50.0 + f64::from(i) * 22.0, 100.0, 20.0));
        }
        for i in 0..4 {
            strokes.push(letter(50.0 + f64::from(i) * 22.0, 160.0, 20.0));
        }
        strokes.push(dot(75.0, 92.0));
        strokes.push(letter(200.0, 162.0, 18.0));
        let lines = find_lines(&strokes);
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert_eq!(lines[0].strokes.len(), 6);
        assert!(lines[0].strokes.contains(&9));
        assert_eq!(lines[1].strokes.len(), 5);
        let again = find_lines(&strokes);
        assert_eq!(lines[0].key, again[0].key);
        strokes[0].points[0].x += 3.0;
        assert_ne!(find_lines(&strokes)[0].key, lines[0].key);
    }

    #[test]
    fn keys_survive_the_rounding_of_a_file() {
        let mut ink = vec![
            letter(50.2487, 100.7461, 20.0),
            letter(80.7499, 100.0, 21.3),
        ];
        let origin = (0.0, -12.5);
        let of = |stroke: &Stroke| stroke_key(stroke, origin, 100.0);
        let (key, first) = (find_lines(&ink)[0].key.clone(), of(&ink[0]));
        assert_eq!(key_of(&ink, &[1, 0]), key);
        for p in ink.iter_mut().flat_map(|s| &mut s.points) {
            (p.x, p.y) = ((p.x * 100.0).round() / 100.0, (p.y * 100.0).round() / 100.0);
        }
        assert_eq!(find_lines(&ink)[0].key, key);
        assert_eq!(of(&ink[0]), first);
        ink[0].points[2].x += 0.1;
        assert_ne!(of(&ink[0]), first);
    }

    #[test]
    fn far_apart_words_are_separate_lines() {
        let strokes = vec![letter(50.0, 100.0, 20.0), letter(600.0, 100.0, 20.0)];
        assert_eq!(find_lines(&strokes).len(), 2);
    }
    /// `count` letters in a row that rises by `slope`, with a long tail on every fourth.
    fn row(x: f64, y: f64, count: u32, slope: f64) -> Vec<Stroke> {
        let letters = (0..count).map(|i| {
            let along = f64::from(i) * 22.0;
            let mut stroke = letter(x + along, y - along * slope, 20.0);
            if i % 4 == 1 {
                let end = *stroke.points.last().unwrap();
                stroke.points.push(InkPoint::at(end.x, end.y + 22.0));
            }
            stroke
        });
        letters.collect()
    }

    fn sizes(strokes: &[Stroke]) -> Vec<usize> {
        let lines = find_lines(strokes);
        lines.iter().map(|l| l.strokes.len()).collect()
    }

    #[test]
    fn sloping_lines_stay_whole_and_apart() {
        // Over their length they rise by more than the space between them.
        let strokes = [row(0.0, 200.0, 24, 0.12), row(0.0, 240.0, 24, 0.12)].concat();
        assert_eq!(sizes(&strokes), [24, 24]);
    }

    #[test]
    fn tails_that_touch_the_next_line_do_not_join_it() {
        let strokes = [row(0.0, 100.0, 12, 0.0), row(0.0, 134.0, 12, 0.0)].concat();
        assert_eq!(sizes(&strokes), [12, 12]);
    }

    #[test]
    fn the_order_of_writing_does_not_matter() {
        let mut strokes = [row(0.0, 100.0, 9, 0.05), row(0.0, 150.0, 7, 0.05)].concat();
        let keys = |s: &[Stroke]| -> Vec<String> {
            find_lines(s).into_iter().map(|line| line.key).collect()
        };
        let before = keys(&strokes);
        strokes.reverse();
        assert_eq!(keys(&strokes), before);
    }

    #[test]
    fn dots_alone_and_flat_strokes_are_lines_too() {
        assert_eq!(sizes(&[dot(10.0, 10.0)]), [1]);
        let mut dash = letter(0.0, 50.0, 20.0);
        dash.points.iter_mut().for_each(|p| p.y = 50.0);
        assert_eq!(sizes(&[dash]), [1]);
        assert!(find_lines(&[]).is_empty());
    }

    /// How many pixels of the image are dark, down its middle column.
    fn thickness(png: &[u8]) -> usize {
        let image = Pixmap::decode_png(png).unwrap();
        let x = image.width() / 2;
        let dark = |y: &u32| image.pixel(x, *y).unwrap().red() < 128;
        (0..image.height()).filter(dark).count()
    }

    /// A flat stroke of a formula, `length` long.
    fn dash(length: f64, width: f64) -> Stroke {
        Stroke {
            id: StrokeId(0),
            style: StrokeStyle {
                width,
                ..StrokeStyle::default()
            },
            points: (0..20)
                .map(|i| InkPoint::at(f64::from(i) * length / 19.0, 0.0))
                .collect(),
        }
    }

    #[test]
    fn hairlines_in_formulas_are_drawn_thicker() {
        let drawn = |length, width| thickness(&ink_png(&[dash(length, width)], &[0], 896).unwrap());
        let least = drawn(3000.0, 1.0);
        assert!((2..=5).contains(&least), "{least}");
        assert!(drawn(3000.0, 3.0).abs_diff(least) <= 1);
        assert!(drawn(900.0, 0.5).abs_diff(least) <= 1);
        assert!(drawn(300.0, 6.0) > 2 * least);
    }

    #[test]
    fn formula_reader_follows_the_path_of_patterned_pens() {
        use ductus_core::LinePattern;
        let mut ink = [letter(0.0, 0.0, 48.0), letter(60.0, 0.0, 48.0)];
        let solid = ink_png(&ink, &[0, 1], 448).unwrap();
        ink[0].style.pattern = LinePattern::Dashed;
        ink[1].style.pattern = LinePattern::Dotted;
        let before = ink.clone();
        let image = ink_png(&ink, &[0, 1], 448).unwrap();
        assert_eq!(ink, before);
        assert!(image == solid);
    }

    #[test]
    fn other_formulas_are_drawn_as_they_are() {
        let strokes = [dash(300.0, 3.0), letter(20.0, 10.0, 40.0)];
        let rect = ductus_ink::bounds(&strokes[0]).union(ductus_ink::bounds(&strokes[1]));
        let plain = render(
            &strokes,
            &[0, 1],
            rect,
            896.0 / rect.width(),
            896.0 * 0.05,
            1.0,
        );
        assert_eq!(ink_png(&strokes, &[0, 1], 896), plain);
    }

    /// Ink from `tests/fixtures/ink`, where the application's tests with real models use it too.
    fn fixture(json: &str) -> Vec<Stroke> {
        let strokes: Vec<serde_json::Value> = serde_json::from_str(json).unwrap();
        let point =
            |p: &serde_json::Value| InkPoint::at(p[0].as_f64().unwrap(), p[1].as_f64().unwrap());
        let stroke = |s: &serde_json::Value| Stroke {
            id: StrokeId(0),
            style: StrokeStyle {
                width: s["width"].as_f64().unwrap(),
                ..StrokeStyle::default()
            },
            points: s["points"].as_array().unwrap().iter().map(point).collect(),
        };
        strokes.iter().map(stroke).collect()
    }

    #[test]
    fn thick_pens_are_not_thickened_with_the_thin_ones() {
        // The thick bars of an equals sign among thin strokes would become one: a minus.
        let ink = fixture(include_str!("../../../tests/fixtures/ink/mixed-pens.json"));
        let all: Vec<usize> = (0..ink.len()).collect();
        let image = Pixmap::decode_png(&ink_png(&ink, &all, 896).unwrap()).unwrap();
        let x = (f64::from(image.width()) * 0.786) as u32;
        let dark = |y| image.pixel(x, y).unwrap().red() < 128;
        let runs = (1..image.height()).filter(|&y| dark(y) && !dark(y - 1));
        assert_eq!(runs.count(), 2);
    }

    #[test]
    fn a_thin_pen_among_thick_ones_is_thickened() {
        let pens = |thin: f64| {
            let mut ink = [0.0, 400.0, 800.0].map(|x| letter(x, 0.0, 300.0));
            ink[1].style.width = thin;
            ink[0].style.width = 9.0;
            ink[2].style.width = 9.0;
            ink_png(&ink, &[0, 1, 2], 896).unwrap()
        };
        let least = FORMULA_PEN * 1100.0;
        assert!(pens(1.0) == pens(least * 0.9));
        assert!(pens(1.0) != pens(least * 1.5));
    }

    #[test]
    fn short_words_above_each_other_stay_apart() {
        let word = |y: f64| [0.0, 14.0, 28.0].map(|x| letter(x, y, 20.0));
        assert_eq!(sizes(&[word(0.0), word(23.5)].concat()), [3, 3]);
        let lot = fixture(include_str!(
            "../../../tests/fixtures/ink/stacked-words.json"
        ));
        assert_eq!(sizes(&lot), [4, 4]);
        // The cross of a t is not a row of its own.
        let mut cross = letter(0.0, 6.0, 20.0);
        cross
            .points
            .iter_mut()
            .for_each(|p| (p.x, p.y) = (p.x * 3.0, 6.0));
        assert_eq!(sizes(&[&word(0.0)[..], &[cross]].concat()), [4]);
    }

    #[test]
    fn a_drawing_beside_a_line_does_not_change_the_order() {
        let mut strokes = [row(0.0, 100.0, 9, 0.0), row(0.0, 150.0, 9, 0.0)].concat();
        strokes.push(letter(240.0, 40.0, 220.0));
        let lines = find_lines(&strokes);
        assert!(lines[0].strokes.contains(&0), "{lines:?}");
    }
}
