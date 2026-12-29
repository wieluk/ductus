//! Text read from handwriting, kept for as long as the ink it was read from stays as it is.
//!
//! Lines may be found differently later: after more was written beside them, or by a newer
//! version. What was read stays until its ink changes or all of it has been read again.

use super::{place, point_count};
use ductus_core::{Document, ItemRef, SheetRect, Stroke, Tool, sheet_at, stack_sheets};
use ductus_format::RecognizedLine;
use ductus_hwr::{InkLine, find_lines, key_of, stroke_key};
use ductus_pdf::ReadLine;
use kurbo::Rect;
use std::collections::{HashMap, HashSet};

/// Places are rounded in the files.
const ROUNDING: f64 = 0.1;

/// Ends the key of a reading that maybe has strokes of other lines among its own. It is the key
/// that was in the file, so the reading becomes a line's once that is found.
const UNSURE: char = '?';

#[derive(Debug, Clone)]
struct Reading {
    /// Without `ink` it holds only while a line has its key.
    line: RecognizedLine,
    points: usize,
}

impl Reading {
    fn of(mut line: RecognizedLine, ink: &Ink, own: &Own) -> Self {
        if own.certain {
            line.key = key_of(ink.strokes, &own.strokes);
        } else if !line.key.ends_with(UNSURE) {
            line.key.push(UNSURE);
        }
        line.ink = ink.keys_of(&own.strokes);
        Self {
            line,
            points: point_count(ink.strokes, &own.strokes),
        }
    }

    fn certain(&self) -> bool {
        !self.line.key.ends_with(UNSURE)
    }

    /// Of the line it was read from.
    fn key(&self) -> &str {
        self.line.key.trim_end_matches(UNSURE)
    }
}

/// What was read on a page, also from ink that is gone: undo may bring it back.
#[derive(Default, Clone)]
pub(super) struct Readings {
    read: Vec<Reading>,
    /// The ink of lines being read now, by their keys.
    asked: HashMap<String, (Vec<u64>, usize)>,
}

impl Readings {
    /// From a page's file, whose lines were read from the ink that is in it.
    pub fn from_page(strokes: &[Stroke], lines: Vec<RecognizedLine>) -> Self {
        if lines.is_empty() {
            return Self::default();
        }
        let ink = Ink::new(strokes, page_key);
        let mut places = Places::new(strokes);
        let boxed = |line: &RecognizedLine| {
            let (x, y, w, h) = line.rect;
            Rect::new(x, y, x + w, y + h)
        };
        let boxes: Vec<Rect> = lines.iter().map(boxed).collect();
        let read = lines.into_iter().filter_map(|line| {
            let own = if line.ink.is_empty() {
                let rect = boxed(&line);
                // Itself, or also another line whose ink isn't its own.
                let alone = || boxes.iter().filter(|b| holds(rect, **b)).count() == 1;
                match places.ink_of(rect, |own| key_of(strokes, own) == line.key) {
                    Some(own) if own.certain => own,
                    // Another pen width moves the edges of the box, but isn't other ink. And
                    // earlier versions made keys that can't be made again from the file.
                    found => places
                        .line_with(&line.key)
                        .or_else(|| alone().then(|| places.line_filling(rect))?)
                        .or(found)?,
                }
            } else {
                Own {
                    strokes: ink.find(&line.ink)?,
                    certain: !line.key.ends_with(UNSURE),
                }
            };
            Some(Reading::of(line, &ink, &own))
        });
        Self {
            read: read.collect(),
            asked: HashMap::new(),
        }
    }

    /// From a PDF, whose ink has coordinates of its own on each page.
    pub fn from_pdf(doc: &Document, lines: Vec<ReadLine>) -> Self {
        if lines.is_empty() {
            return Self::default();
        }
        let sheets = stack_sheets(doc.pdf_sheets());
        let strokes = doc.strokes();
        let ink = Ink::new(strokes, page_key);
        let saved = Ink::new(strokes, |s| pdf_key(s, &sheets));
        let mut places = Places::new(strokes);
        let read = lines.into_iter().filter_map(|line| {
            let &(x0, y0, _, _) = sheets.get(line.page)?;
            let (x, y, w, h) = line.rect;
            let rect = Rect::new(x + x0, y + y0, x + x0 + w, y + y0 + h);
            let points = line.points;
            let right = |own: &[usize]| point_count(strokes, own) == points;
            let own = if line.ink.is_empty() {
                places.ink_of(rect, right)?
            } else {
                let strokes = saved.find(&line.ink)?;
                Own {
                    certain: right(&strokes),
                    strokes,
                }
            };
            // Fewer points than were read: some of the ink is gone. More: some isn't its own.
            if point_count(strokes, &own.strokes) < points {
                return None;
            }
            let read = RecognizedLine {
                key: String::new(),
                text: line.text,
                rect: place(rect),
                lang: line.lang,
                ink: Vec::new(),
            };
            Some(Reading {
                points,
                ..Reading::of(read, &ink, &own)
            })
        });
        Self {
            read: read.collect(),
            asked: HashMap::new(),
        }
    }

    pub fn has(&self, key: &str) -> bool {
        self.read.iter().any(|r| r.key() == key)
    }

    /// `line` is about to be read.
    pub fn ask(&mut self, strokes: &[Stroke], line: &InkLine) {
        let mut ink: Vec<u64> = line
            .strokes
            .iter()
            .map(|&i| page_key(&strokes[i]))
            .collect();
        ink.sort_unstable();
        let points = point_count(strokes, &line.strokes);
        self.asked.insert(line.key.clone(), (ink, points));
    }

    /// Takes in what was read, in place of what was read from the same line before.
    pub fn add(&mut self, mut line: RecognizedLine) {
        self.read.retain(|r| r.key() != line.key);
        let (ink, points) = self.asked.remove(&line.key).unwrap_or_default();
        line.ink = ink;
        self.read.push(Reading { line, points });
    }

    /// The readings that hold for the ink there is, each piece of it as few times as possible:
    /// those of lines as they are found now, then others with ink that these leave out.
    fn holding(&self, ink: &Ink) -> Vec<Reading> {
        if self.read.is_empty() {
            return Vec::new();
        }
        let lines = find_lines(ink.strokes);
        let lines: HashMap<&str, &InkLine> = lines.iter().map(|l| (l.key.as_str(), l)).collect();
        let (mut held, mut others) = (Vec::new(), Vec::new());
        let mut covered: HashSet<u64> = HashSet::new();
        for reading in &self.read {
            if let Some(line) = lines.get(reading.key()) {
                let mut now = reading.line.clone();
                now.key.clone_from(&line.key);
                now.rect = place(line.rect);
                now.ink = ink.keys_of(&line.strokes);
                covered.extend(&now.ink);
                held.push(Reading {
                    line: now,
                    points: point_count(ink.strokes, &line.strokes),
                });
            } else if !reading.line.ink.is_empty() {
                others.push(reading);
            }
        }
        // While a line was being written, its beginning was read too.
        others.sort_by_key(|r| std::cmp::Reverse(r.line.ink.len()));
        for reading in others {
            if reading.line.ink.iter().all(|key| covered.contains(key)) {
                continue;
            }
            let Some(own) = ink.find(&reading.line.ink) else {
                continue;
            };
            if reading.certain() {
                covered.extend(&reading.line.ink);
            }
            let mut reading = reading.clone();
            if let Some(rect) = bounds(ink.strokes, &own) {
                reading.line.rect = place(rect);
            }
            held.push(reading);
        }
        held
    }

    /// As a page's file keeps them.
    pub fn for_page(&self, strokes: &[Stroke]) -> Vec<RecognizedLine> {
        let held = self.holding(&Ink::new(strokes, page_key));
        held.into_iter().map(|r| r.line).collect()
    }

    /// As a PDF keeps them.
    pub fn for_pdf(&self, doc: &Document) -> Vec<ReadLine> {
        let sheets = stack_sheets(doc.pdf_sheets());
        let strokes = doc.strokes();
        let ink = Ink::new(strokes, page_key);
        let line = |r: Reading| {
            let (x, y, w, h) = r.line.rect;
            let page = sheet_at(&sheets, y)?;
            let own = ink.find(&r.line.ink)?;
            Some(ReadLine {
                page,
                rect: (x - sheets[page].0, y - sheets[page].1, w, h),
                points: r.points,
                text: r.line.text,
                lang: r.line.lang,
                ink: own.iter().map(|&i| pdf_key(&strokes[i], &sheets)).collect(),
            })
        };
        let held = self.holding(&ink);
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
        let was = Ink::new(before.strokes(), page_key);
        let now = Ink::new(after.strokes(), page_key);
        let moved = |r: Reading| {
            let own = was.find(&r.line.ink)?;
            let there = own.iter().map(|&i| ids.get(&was.strokes[i].id.0).copied());
            let there: Vec<usize> = there.collect::<Option<_>>()?;
            let (from, to) = (bounds(was.strokes, &own)?, bounds(now.strokes, &there)?);
            // A turned line reads differently.
            let same = (from.width() - to.width()).abs() < 1.0
                && (from.height() - to.height()).abs() < 1.0;
            let own = Own {
                strokes: there,
                certain: r.certain(),
            };
            let mut line = r.line;
            line.rect = place(to);
            same.then(|| Reading {
                points: r.points,
                ..Reading::of(line, &now, &own)
            })
        };
        let held = self.holding(&was);
        Self {
            read: held.into_iter().filter_map(moved).collect(),
            asked: HashMap::new(),
        }
    }
}

/// Of a stroke in a page, which keeps hundredths of a unit.
fn page_key(stroke: &Stroke) -> u64 {
    stroke_key(stroke, (0.0, 0.0), 100.0)
}

/// Of a stroke in a PDF.
fn pdf_key(stroke: &Stroke, sheets: &[SheetRect]) -> u64 {
    let sheet = ItemRef::Stroke(stroke).sheet(sheets).map(|i| sheets[i]);
    let origin = sheet.map_or((0.0, 0.0), |(x, y, _, _)| (x, y));
    stroke_key(stroke, origin, ductus_pdf::INK_STEPS)
}

/// All strokes with their fingerprints. Some may have the same: a stroke pasted onto itself.
struct Ink<'a> {
    strokes: &'a [Stroke],
    keys: Vec<u64>,
    places: HashMap<u64, Vec<usize>>,
}

impl<'a> Ink<'a> {
    fn new(strokes: &'a [Stroke], key: impl Fn(&Stroke) -> u64) -> Self {
        let keys: Vec<u64> = strokes.iter().map(key).collect();
        let mut places: HashMap<u64, Vec<usize>> = HashMap::new();
        for (i, &key) in keys.iter().enumerate() {
            places.entry(key).or_default().push(i);
        }
        Self {
            strokes,
            keys,
            places,
        }
    }

    fn keys_of(&self, own: &[usize]) -> Vec<u64> {
        let mut keys: Vec<u64> = own.iter().map(|&i| self.keys[i]).collect();
        keys.sort_unstable();
        keys
    }

    /// The strokes with these fingerprints, if all are there, each as often as it is listed.
    fn find(&self, keys: &[u64]) -> Option<Vec<usize>> {
        let mut keys = keys.to_vec();
        keys.sort_unstable();
        let mut found = Vec::with_capacity(keys.len());
        for same in keys.chunk_by(|a, b| a == b) {
            found.extend(self.places.get(&same[0])?.get(..same.len())?);
        }
        Some(found)
    }
}

fn bounds(strokes: &[Stroke], own: &[usize]) -> Option<Rect> {
    let all = own.iter().map(|&i| ductus_ink::bounds(&strokes[i]));
    all.reduce(|a, b| a.union(b))
}

/// Finds the ink a line in the file of an earlier version was read from, which doesn't tell.
struct Places<'a> {
    strokes: &'a [Stroke],
    /// Of the pen strokes, only those are read. Measured once they are needed.
    bounds: Option<Vec<(usize, Rect)>>,
    /// The lines there are now, and which of them each stroke is in; also once needed.
    lines: Option<(Vec<InkLine>, HashMap<usize, usize>)>,
}

struct Own {
    strokes: Vec<usize>,
    /// Exactly these strokes; else there may be some of other lines among them.
    certain: bool,
}

impl Own {
    fn certain(strokes: Vec<usize>) -> Self {
        Self {
            strokes,
            certain: true,
        }
    }
}

impl<'a> Places<'a> {
    fn new(strokes: &'a [Stroke]) -> Self {
        Self {
            strokes,
            bounds: None,
            lines: None,
        }
    }

    fn lines(&mut self) -> &(Vec<InkLine>, HashMap<usize, usize>) {
        self.lines.get_or_insert_with(|| {
            let lines = find_lines(self.strokes);
            let of = lines.iter().enumerate();
            let of = of.flat_map(|(n, line)| line.strokes.iter().map(move |&i| (i, n)));
            let of = of.collect();
            (lines, of)
        })
    }

    fn line_with(&mut self, key: &str) -> Option<Own> {
        let line = self.lines().0.iter().find(|l| l.key == key)?;
        Some(Own::certain(line.strokes.clone()))
    }

    /// The line there is now that alone fills `rect`.
    fn line_filling(&mut self, rect: Rect) -> Option<Own> {
        let mut filling = self.lines().0.iter().filter(|l| same(l.rect, rect));
        let line = filling.next()?;
        let only = filling.next().is_none();
        only.then(|| Own::certain(line.strokes.clone()))
    }

    /// The strokes in `rect`, or those of them that are `right`; none when they don't fill it, so
    /// some must have gone.
    fn ink_of(&mut self, rect: Rect, right: impl Fn(&[usize]) -> bool) -> Option<Own> {
        let strokes = self.strokes;
        let bounds = self.bounds.get_or_insert_with(|| {
            let pen = strokes.iter().enumerate();
            let pen = pen.filter(|(_, s)| s.style.tool == Tool::Pen && !s.points.is_empty());
            pen.map(|(i, s)| (i, ductus_ink::bounds(s))).collect()
        });
        let inside = bounds.iter().filter(|(_, b)| holds(rect, *b));
        let inside: Vec<(usize, Rect)> = inside.copied().collect();
        let fills = |own: &[(usize, Rect)]| {
            let all = own.iter().map(|o| o.1).reduce(|a, b| a.union(b));
            all.is_some_and(|b| same(b, rect))
        };
        let of = |own: &[(usize, Rect)]| -> Vec<usize> { own.iter().map(|o| o.0).collect() };
        if !fills(&inside) {
            return None;
        }
        let all = of(&inside);
        if right(&all) {
            return Some(Own::certain(all));
        }
        // Lines reach into each other's boxes: only those of one line now, or all but those.
        let line_of = &self.lines().1;
        let mut here: Vec<usize> = all.iter().filter_map(|i| line_of.get(i).copied()).collect();
        here.sort_unstable();
        here.dedup();
        if here.len() > 1 {
            for line in here {
                let (of_it, others): (Vec<_>, Vec<_>) = inside
                    .iter()
                    .partition(|(i, _)| line_of.get(i) == Some(&line));
                for own in [of_it, others] {
                    if fills(&own) && right(&of(&own)) {
                        return Some(Own::certain(of(&own)));
                    }
                }
            }
        }
        Some(Own {
            strokes: all,
            certain: false,
        })
    }
}

/// `inner` is within `outer`, as files round them.
fn holds(outer: Rect, inner: Rect) -> bool {
    let outer = outer.inflate(ROUNDING, ROUNDING);
    outer.x0 <= inner.x0 && outer.y0 <= inner.y0 && outer.x1 >= inner.x1 && outer.y1 >= inner.y1
}

/// The same box in a file.
fn same(a: Rect, b: Rect) -> bool {
    let off = [a.x0 - b.x0, a.y0 - b.y0, a.x1 - b.x1, a.y1 - b.y1];
    off.iter().all(|d| d.abs() <= 2.0 * ROUNDING)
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
            ink: Vec::new(),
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
                ink: Vec::new(),
            });
            let old = usize::from(left == 2);
            let now = texts(&readings, &ink);
            assert_eq!(now.iter().filter(|t| *t == "lot lot").count(), old);
        }
        assert_eq!(texts(&readings, &ink), ["kept", "lot", "lot"]);
    }

    #[test]
    fn a_line_of_an_earlier_version_is_not_read_again() {
        let ink = [word(0.0, 0.0, 3), word(0.0, 200.0, 4)].concat();
        let lines = find_lines(&ink);
        let mut old = line(&ink, &[0, 1, 2], "old");
        old.key = "0123456789abcdef".into();
        let readings = Readings::from_page(&ink, vec![old]);
        assert!(readings.has(&lines[0].key) && !readings.has(&lines[1].key));
        // Two rows it read as one are.
        let (ink, readings) = regrouped();
        let of = |rows: std::ops::Range<usize>| {
            let mut old = line(&ink, &rows.collect::<Vec<_>>(), "old");
            old.key = "0123456789abcdef".into();
            Readings::from_page(&ink, vec![old])
        };
        let both = of(0..6);
        assert_eq!(texts(&both, &ink), ["old"]);
        assert!(find_lines(&ink).iter().all(|l| !both.has(&l.key)));
        // Also after it was saved, which tells its strokes.
        let both = Readings::from_page(&ink, both.for_page(&ink));
        assert_eq!(texts(&both, &ink), ["old"]);
        assert!(find_lines(&ink).iter().all(|l| !both.has(&l.key)));
        assert!(readings.has(&find_lines(&ink)[2].key));
    }

    #[test]
    fn ink_changed_by_other_programs_loses_its_text() {
        let ink = word(0.0, 0.0, 5);
        let saved = Readings::from_page(&ink, vec![line(&ink, &[0, 1, 2, 3, 4], "word")]);
        let saved = saved.for_page(&ink);
        // The box is still filled.
        let gone = [&ink[..2], &ink[3..]].concat();
        let mut changed = ink.clone();
        changed[2].points[2].x += 5.0;
        for now in [&gone, &changed] {
            assert!(texts(&Readings::from_page(now, saved.clone()), now).is_empty());
        }
        // Another order isn't another ink.
        let turned: Vec<Stroke> = ink.iter().rev().cloned().collect();
        assert_eq!(
            texts(&Readings::from_page(&turned, saved), &turned),
            ["word"]
        );
    }

    #[test]
    fn a_stroke_drawn_twice_is_two_strokes() {
        for off in [0.0, 0.1] {
            let ink = word(0.0, 0.0, 4);
            let mut twice = ink.clone();
            twice.insert(2, ink[1].clone());
            twice[2].points[1].x += off;
            let own = [0, 1, 2, 3, 4];
            let readings = Readings::from_page(&twice, vec![line(&twice, &own, "twice")]);
            assert_eq!(texts(&readings, &twice), ["twice"]);
            assert!(texts(&readings, &ink).is_empty());
            // Undone, also after saving.
            let again = Readings::from_page(&twice, readings.for_page(&twice));
            assert_eq!(texts(&again, &twice), ["twice"]);
            assert!(texts(&again, &ink).is_empty());
        }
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
        let both = [
            line(&ink, &[0, 1, 2], "around"),
            line(&ink, &[3, 4, 5], "within"),
        ];
        let readings = Readings::from_page(&ink, both.to_vec());
        assert_eq!(texts(&readings, &ink), ["around", "within"]);
        assert_eq!(texts(&readings, &ink[..3]), ["around"]);
        assert_eq!(texts(&readings, &ink[1..]), ["within"]);
    }

    #[test]
    fn another_pen_width_is_the_same_ink() {
        let (mut ink, readings) = regrouped();
        let lines = readings.for_page(&ink);
        ink.iter_mut().for_each(|s| s.style.width = 9.0);
        assert_eq!(texts(&readings, &ink), ["kept", "lot lot"]);
        let again = Readings::from_page(&ink, lines.clone());
        assert_eq!(texts(&again, &ink), ["kept", "lot lot"]);
        // An earlier version left the old box in the file and didn't tell the strokes.
        let mut old = lines;
        old.iter_mut().for_each(|l| l.ink.clear());
        assert_eq!(texts(&Readings::from_page(&ink, old), &ink), ["kept"]);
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
        // Changed by one: the number of points is the same. An earlier version doesn't tell.
        let mut changed = ink.clone();
        changed[1].points[2].x += 1.0;
        let changed = doc(&changed);
        let mut lines = readings.for_pdf(&all);
        let read =
            |lines: &[ReadLine]| texts(&Readings::from_pdf(&changed, lines.to_vec()), &changed);
        assert_eq!(read(&lines), ["kept"]);
        lines.iter_mut().for_each(|l| l.ink.clear());
        assert_eq!(read(&lines), ["kept", "lot lot"]);
    }
}
