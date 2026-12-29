//! Text read from handwriting, kept for as long as the ink it was read from stays as it is.
//!
//! Lines may be found differently later: after more was written beside them, or by a newer
//! version. What was read stays until its ink changes or all of it has been read again.

use super::{place, point_count};
use ductus_core::{Document, Stroke, Tool, sheet_at, stack_sheets};
use ductus_format::RecognizedLine;
use ductus_hwr::{InkLine, find_lines, key_of, stroke_key};
use ductus_pdf::ReadLine;
use kurbo::Rect;
use std::collections::{HashMap, HashSet};

/// Places are rounded in the files.
const ROUNDING: f64 = 0.1;

#[derive(Debug, Clone)]
struct Reading {
    line: RecognizedLine,
    /// The strokes it was read from, as `stroke_key` tells them. Empty when that isn't known:
    /// then it holds only while a line has its key.
    ink: HashSet<u64>,
    points: usize,
    /// Exactly these strokes; else there may be some of other lines among them.
    certain: bool,
}

impl Reading {
    fn of(line: RecognizedLine, strokes: &[Stroke], own: &Own) -> Self {
        Self {
            line,
            ink: own
                .strokes
                .iter()
                .map(|&i| stroke_key(&strokes[i]))
                .collect(),
            points: point_count(strokes, &own.strokes),
            certain: own.certain,
        }
    }
}

/// What was read on a page, also from ink that is gone: undo may bring it back.
#[derive(Default, Clone)]
pub(super) struct Readings {
    read: Vec<Reading>,
    /// The ink of lines being read now, by their keys.
    asked: HashMap<String, (HashSet<u64>, usize)>,
}

impl Readings {
    /// From a page's file, whose lines were read from the ink that is in it.
    pub fn from_page(strokes: &[Stroke], lines: Vec<RecognizedLine>) -> Self {
        let mut places = Places::new(strokes);
        let read = lines.into_iter().filter_map(|line| {
            let (x, y, w, h) = line.rect;
            let rect = Rect::new(x, y, x + w, y + h);
            let own = match places.ink_of(rect, |own| key_of(strokes, own) == line.key) {
                Some(own) if own.certain => own,
                // Another pen width moves the edges of the box, but isn't other ink.
                found => places.line_with(&line.key).or(found)?,
            };
            Some(Reading::of(line, strokes, &own))
        });
        Self {
            read: read.collect(),
            asked: HashMap::new(),
        }
    }

    /// From a PDF, which knows lines by place and number of points: the ink's coordinates are
    /// rounded to its own units.
    pub fn from_pdf(doc: &Document, lines: Vec<ReadLine>) -> Self {
        if lines.is_empty() {
            return Self::default();
        }
        let sheets = stack_sheets(doc.pdf_sheets());
        let strokes = doc.strokes();
        let mut places = Places::new(strokes);
        let read = lines.into_iter().filter_map(|line| {
            let &(x0, y0, _, _) = sheets.get(line.page)?;
            let (x, y, w, h) = line.rect;
            let rect = Rect::new(x + x0, y + y0, x + x0 + w, y + y0 + h);
            let points = line.points;
            let own = places.ink_of(rect, |own| point_count(strokes, own) == points)?;
            let mut key = key_of(strokes, &own.strokes);
            if !own.certain {
                // Fewer points than were read: some of the ink is gone.
                if point_count(strokes, &own.strokes) < points {
                    return None;
                }
                // Else some belong to other lines. No line has this key, so all are read again.
                key.push('?');
            }
            let read = RecognizedLine {
                key,
                text: line.text,
                rect: place(rect),
                lang: line.lang,
            };
            Some(Reading {
                points,
                ..Reading::of(read, strokes, &own)
            })
        });
        Self {
            read: read.collect(),
            asked: HashMap::new(),
        }
    }

    pub fn has(&self, key: &str) -> bool {
        self.read.iter().any(|r| r.line.key == key)
    }

    /// `line` is about to be read.
    pub fn ask(&mut self, strokes: &[Stroke], line: &InkLine) {
        let ink = line.strokes.iter().map(|&i| stroke_key(&strokes[i]));
        let points = point_count(strokes, &line.strokes);
        self.asked.insert(line.key.clone(), (ink.collect(), points));
    }

    /// Takes in what was read, in place of what was read from the same line before.
    pub fn add(&mut self, line: RecognizedLine) {
        self.read.retain(|r| r.line.key != line.key);
        let (ink, points) = self.asked.remove(&line.key).unwrap_or_default();
        self.read.push(Reading {
            line,
            ink,
            points,
            certain: true,
        });
    }

    /// The readings that hold for the ink there is, each piece of it as few times as possible:
    /// those of lines as they are found now, then others with ink that these leave out.
    fn holding(&self, strokes: &[Stroke]) -> Vec<Reading> {
        if self.read.is_empty() {
            return Vec::new();
        }
        let lines = find_lines(strokes);
        let lines: HashMap<&str, &InkLine> = lines.iter().map(|l| (l.key.as_str(), l)).collect();
        let (mut held, mut others) = (Vec::new(), Vec::new());
        let mut covered: HashSet<u64> = HashSet::new();
        for reading in &self.read {
            if let Some(line) = lines.get(reading.line.key.as_str()) {
                let own = Own {
                    strokes: line.strokes.clone(),
                    certain: true,
                };
                let mut reading = Reading::of(reading.line.clone(), strokes, &own);
                reading.line.rect = place(line.rect);
                covered.extend(&reading.ink);
                held.push(reading);
            } else if !reading.ink.is_empty() {
                others.push(reading);
            }
        }
        if others.is_empty() {
            return held;
        }
        let there: HashSet<u64> = strokes.iter().map(stroke_key).collect();
        others.retain(|r| r.ink.is_subset(&there));
        // While a line was being written, its beginning was read too.
        others.sort_by_key(|r| std::cmp::Reverse(r.ink.len()));
        for reading in others {
            if !reading.ink.is_subset(&covered) {
                if reading.certain {
                    covered.extend(&reading.ink);
                }
                let mut reading = reading.clone();
                if let Some(rect) = bounds(strokes, &ink_in(strokes, &reading.ink)) {
                    reading.line.rect = place(rect);
                }
                held.push(reading);
            }
        }
        held
    }

    /// As a page's file keeps them.
    pub fn for_page(&self, strokes: &[Stroke]) -> Vec<RecognizedLine> {
        let held = self.holding(strokes);
        held.into_iter().map(|r| r.line).collect()
    }

    /// As a PDF keeps them.
    pub fn for_pdf(&self, doc: &Document) -> Vec<ReadLine> {
        let sheets = stack_sheets(doc.pdf_sheets());
        let line = |r: Reading| {
            let (x, y, w, h) = r.line.rect;
            let page = sheet_at(&sheets, y)?;
            Some(ReadLine {
                page,
                rect: (x - sheets[page].0, y - sheets[page].1, w, h),
                points: r.points,
                text: r.line.text,
                lang: r.line.lang,
            })
        };
        let held = self.holding(doc.strokes());
        held.into_iter().filter_map(line).collect()
    }

    /// Lines that only moved keep the text read from them.
    pub fn moved(&self, before: &Document, after: &Document) -> Self {
        let ids: HashMap<u64, usize> = after
            .strokes()
            .iter()
            .enumerate()
            .map(|(i, s)| (s.id.0, i))
            .collect();
        let moved = |r: Reading| {
            let was = ink_in(before.strokes(), &r.ink);
            let now = was.iter().map(|&i| ids.get(&before.strokes()[i].id.0));
            let now: Vec<usize> = now.map(|i| i.copied()).collect::<Option<_>>()?;
            let (from, to) = (
                bounds(before.strokes(), &was)?,
                bounds(after.strokes(), &now)?,
            );
            // A turned line reads differently.
            let same = (from.width() - to.width()).abs() < 1.0
                && (from.height() - to.height()).abs() < 1.0;
            let mut line = r.line;
            if key_of(before.strokes(), &was) == line.key {
                line.key = key_of(after.strokes(), &now);
            }
            line.rect = place(to);
            let own = Own {
                strokes: now,
                certain: r.certain,
            };
            same.then(|| Reading {
                points: r.points,
                ..Reading::of(line, after.strokes(), &own)
            })
        };
        let held = self.holding(before.strokes());
        Self {
            read: held.into_iter().filter_map(moved).collect(),
            asked: HashMap::new(),
        }
    }
}

/// The strokes that `ink` tells of.
fn ink_in(strokes: &[Stroke], ink: &HashSet<u64>) -> Vec<usize> {
    let all = (0..strokes.len()).filter(|&i| ink.contains(&stroke_key(&strokes[i])));
    all.collect()
}

fn bounds(strokes: &[Stroke], own: &[usize]) -> Option<Rect> {
    let all = own.iter().map(|&i| ductus_ink::bounds(&strokes[i]));
    all.reduce(|a, b| a.union(b))
}

/// Finds the ink a line in a file was read from.
struct Places<'a> {
    strokes: &'a [Stroke],
    /// Of the pen strokes: only those are read.
    bounds: Vec<(usize, Rect)>,
    /// The lines there are now, once they are needed.
    lines: Option<Vec<(String, HashSet<usize>)>>,
}

struct Own {
    strokes: Vec<usize>,
    /// As in `Reading`.
    certain: bool,
}

impl<'a> Places<'a> {
    fn new(strokes: &'a [Stroke]) -> Self {
        let pen = strokes.iter().enumerate();
        let pen = pen.filter(|(_, s)| s.style.tool == Tool::Pen && !s.points.is_empty());
        Self {
            strokes,
            bounds: pen.map(|(i, s)| (i, ductus_ink::bounds(s))).collect(),
            lines: None,
        }
    }

    fn lines(&mut self) -> &[(String, HashSet<usize>)] {
        self.lines.get_or_insert_with(|| {
            let lines = find_lines(self.strokes).into_iter();
            let line = |l: InkLine| (l.key, l.strokes.into_iter().collect());
            lines.map(line).collect()
        })
    }

    fn line_with(&mut self, key: &str) -> Option<Own> {
        let line = self.lines().iter().find(|(k, _)| k == key)?;
        Some(Own {
            strokes: line.1.iter().copied().collect(),
            certain: true,
        })
    }

    /// The strokes in `rect`, or those of them that are `right`; none when they don't fill it, so
    /// some must have gone.
    fn ink_of(&mut self, rect: Rect, right: impl Fn(&[usize]) -> bool) -> Option<Own> {
        let around = rect.inflate(ROUNDING, ROUNDING);
        let inside = self.bounds.iter().filter(|(_, b)| {
            b.x0 >= around.x0 && b.y0 >= around.y0 && b.x1 <= around.x1 && b.y1 <= around.y1
        });
        let inside: Vec<usize> = inside.map(|&(i, _)| i).collect();
        let strokes = self.strokes;
        let fills = |own: &[usize]| {
            bounds(strokes, own).is_some_and(|b| {
                let off = [
                    b.x0 - rect.x0,
                    b.y0 - rect.y0,
                    b.x1 - rect.x1,
                    b.y1 - rect.y1,
                ];
                off.iter().all(|d| d.abs() <= 2.0 * ROUNDING)
            })
        };
        if !fills(&inside) {
            return None;
        }
        let certain = |strokes| Own {
            strokes,
            certain: true,
        };
        if right(&inside) {
            return Some(certain(inside));
        }
        // Lines reach into each other's boxes: only those of one line now, or all but those.
        for (_, line) in self.lines() {
            let (of, others): (Vec<usize>, Vec<usize>) =
                inside.iter().partition(|i| line.contains(i));
            if of.is_empty() || others.is_empty() {
                continue;
            }
            for own in [of, others] {
                if right(&own) && fills(&own) {
                    return Some(certain(own));
                }
            }
        }
        Some(Own {
            strokes: inside,
            certain: false,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ductus_core::{InkPoint, PageSettings, StrokeId, StrokeStyle};

    /// A word of `letters` letters, 20 high; every other one has a tail.
    fn word(x: f64, y: f64, letters: u32) -> Vec<Stroke> {
        let letter = |i: u32| {
            let left = x + f64::from(i) * 14.0;
            Stroke {
                id: StrokeId(0),
                style: StrokeStyle::default(),
                points: (0..6)
                    .map(|j| {
                        let down = if j % 2 == 0 { 0.0 } else { 20.0 };
                        InkPoint::at(left + f64::from(j) * 2.0, y + down)
                    })
                    .collect(),
            }
        };
        (0..letters).map(letter).collect()
    }

    fn line(strokes: &[Stroke], own: &[usize], text: &str) -> RecognizedLine {
        RecognizedLine {
            key: key_of(strokes, own),
            text: text.into(),
            rect: place(bounds(strokes, own).unwrap()),
            lang: None,
        }
    }

    fn texts(readings: &Readings, strokes: &[Stroke]) -> Vec<String> {
        let mut texts: Vec<String> = readings
            .for_page(strokes)
            .into_iter()
            .map(|l| l.text)
            .collect();
        texts.sort();
        texts
    }

    /// Two rows that an earlier version read as one line, and one it read as it is.
    fn regrouped() -> (Vec<Stroke>, Readings) {
        let ink = [word(0.0, 0.0, 3), word(0.0, 23.5, 3), word(0.0, 200.0, 4)].concat();
        assert_eq!(find_lines(&ink).len(), 3);
        let lines = vec![
            line(&ink, &[0, 1, 2, 3, 4, 5], "lot lot"),
            line(&ink, &[6, 7, 8, 9], "kept"),
        ];
        let readings = Readings::from_page(&ink, lines);
        (ink, readings)
    }

    #[test]
    fn unrelated_ink_leaves_what_was_read_from_lines_found_differently() {
        let (mut ink, readings) = regrouped();
        assert_eq!(texts(&readings, &ink), ["kept", "lot lot"]);
        ink.extend(word(400.0, 400.0, 1));
        assert_eq!(texts(&readings, &ink), ["kept", "lot lot"]);
        // More in the same line as well: it is found with the ink it was read from.
        ink.extend(word(60.0, 200.0, 1));
        assert_eq!(texts(&readings, &ink), ["kept", "lot lot"]);
        // The same after closing the page and opening it again.
        let again = Readings::from_page(&ink, readings.for_page(&ink));
        assert_eq!(texts(&again, &ink), ["kept", "lot lot"]);
    }

    #[test]
    fn erased_and_changed_ink_takes_its_text_along_until_it_is_back() {
        let (ink, readings) = regrouped();
        let erased = [&ink[..2], &ink[3..]].concat();
        assert_eq!(texts(&readings, &erased), ["kept"]);
        let mut moved = ink.clone();
        moved[7].points[2].x += 5.0;
        assert_eq!(texts(&readings, &moved), ["lot lot"]);
        // Undone.
        assert_eq!(texts(&readings, &ink), ["kept", "lot lot"]);
        // Gone from the file by other means: the rest no longer fills the box.
        let lines = readings.for_page(&ink);
        let gone = [&ink[..3], &ink[6..]].concat();
        let again = Readings::from_page(&gone, lines);
        assert_eq!(texts(&again, &gone), ["kept"]);
    }

    #[test]
    fn new_readings_replace_the_old_one_once_they_cover_its_ink() {
        let (ink, mut readings) = regrouped();
        for (line, left) in find_lines(&ink).iter().zip([2, 1]) {
            assert!(!readings.has(&line.key));
            readings.ask(&ink, line);
            readings.add(RecognizedLine {
                key: line.key.clone(),
                text: "lot".into(),
                rect: place(line.rect),
                lang: None,
            });
            let old = usize::from(left == 2);
            let now = texts(&readings, &ink);
            assert_eq!(now.iter().filter(|t| *t == "lot lot").count(), old);
        }
        assert_eq!(texts(&readings, &ink), ["kept", "lot", "lot"]);
    }

    #[test]
    fn the_beginning_of_a_line_is_not_kept_beside_all_of_it() {
        let ink = word(0.0, 0.0, 6);
        let lines = [(2, "ab"), (4, "abcd"), (3, "abc")];
        let mut readings = Readings::default();
        for (count, text) in lines {
            let part = &ink[..count];
            readings.ask(part, &find_lines(part)[0]);
            readings.add(line(part, &(0..count).collect::<Vec<_>>(), text));
        }
        // Not read to its end yet.
        assert_eq!(texts(&readings, &ink), ["abcd"]);
        assert_eq!(texts(&readings, &ink[..3]), ["abc"]);
    }

    #[test]
    fn a_line_in_the_box_of_another_keeps_that_from_no_text() {
        // The first word reaches down around the second, which isn't its ink.
        let mut ink = word(0.0, 0.0, 3);
        ink[1].points.push(InkPoint::at(20.0, 90.0));
        ink[0].points.push(InkPoint::at(-60.0, 60.0));
        ink.extend(word(-40.0, 55.0, 3));
        let own = [0, 1, 2];
        let readings = Readings::from_page(&ink, vec![line(&ink, &own, "around")]);
        assert_eq!(texts(&readings, &ink), ["around"]);
        assert_eq!(texts(&readings, &ink[..3]), ["around"]);
        assert!(texts(&readings, &ink[1..]).is_empty());
    }

    #[test]
    fn another_pen_width_is_the_same_ink() {
        let (mut ink, readings) = regrouped();
        let lines = readings.for_page(&ink);
        ink.iter_mut().for_each(|s| s.style.width = 9.0);
        assert_eq!(texts(&readings, &ink), ["kept", "lot lot"]);
        // An earlier version left the old box in the file.
        assert_eq!(texts(&Readings::from_page(&ink, lines), &ink), ["kept"]);
        let lines = readings.for_page(&ink);
        let again = Readings::from_page(&ink, lines);
        assert_eq!(texts(&again, &ink), ["kept", "lot lot"]);
    }

    #[test]
    fn a_pdf_keeps_lines_found_differently_too() {
        let (ink, readings) = regrouped();
        let doc = |ink: &[Stroke]| {
            let mut doc = Document::with_contents(PageSettings::default(), ink.to_vec());
            doc.set_pdf_sheets(vec![(600.0, 800.0)]);
            doc
        };
        let texts = |readings: &Readings, doc: &Document| -> Vec<String> {
            let lines = readings.for_pdf(doc).into_iter();
            lines.map(|l| l.text).collect()
        };
        let all = doc(&ink);
        let again = Readings::from_pdf(&all, readings.for_pdf(&all));
        assert_eq!(texts(&again, &all), ["kept", "lot lot"]);
        let written = doc(&[ink.clone(), word(400.0, 400.0, 1)].concat());
        assert_eq!(texts(&again, &written), ["kept", "lot lot"]);
        let erased = doc(&ink[1..]);
        assert_eq!(texts(&again, &erased), ["kept"]);
        // A stroke within it, taken out by another program: its box is still filled.
        let within = doc(&[&ink[..1], &ink[2..]].concat());
        let lines = readings.for_pdf(&all);
        assert_eq!(
            texts(&Readings::from_pdf(&within, lines), &within),
            ["kept"]
        );
    }
}
