//! Handwritten lines to text with two CTC models, DE·HTR (German) and PP-OCRv6 (50 languages);
//! with the language unknown both read a line and the more confident reading wins.

use crate::builtin::{err, json};
use crate::image::{gray_scaled, ink_bounds};
use ort::session::Session;
use std::path::Path;
use tiny_skia::Pixmap;

pub(crate) const NO_INK: &str = "no ink";
/// Pixels darker than this count as ink when a line is cut to its strokes.
const INK: u32 = 160;
/// White kept around the ink, times its height. Ductus pads lines by a quarter of their height,
/// which leaves letters too small for these models.
const MARGIN: f32 = 0.05;
/// Ink read as nothing over this width, times the line's height, means that letters were lost:
/// the models give one character per few pixels, too few for narrow or small writing.
const UNREAD: f32 = 0.6;
/// The same for writing in square characters, which leave most steps of a line empty: this many of
/// them, as wide as they are on that line, but no more than `UNREAD_SQUARE` times its height.
const UNREAD_CHARACTERS: f32 = 2.2;
const UNREAD_SQUARE: f32 = 1.25;
/// How much wider such a line is read again.
const WIDER: f32 = 2.0;

/// A line recognizer whose output is one class per column step, decoded greedily.
pub struct Ctc {
    session: Session,
    height: u32,
    channels: usize,
    mean: f32,
    std: f32,
    min_width: u32,
    max_width: u32,
    multiple: u32,
    pad: f32,
    /// Index 0 is the blank.
    chars: Vec<String>,
    /// Right-to-left scripts come out in visual order.
    reverse: bool,
    /// Whether it loses letters of narrow writing, see [`UNREAD`].
    rereads: bool,
}

#[derive(serde::Deserialize)]
struct DehtrConfig {
    alphabet: String,
    image_height: u32,
    max_width: u32,
    output_stride: u32,
}

#[derive(serde::Deserialize)]
struct PaddleConfig {
    #[serde(rename = "PreProcess")]
    pre: PaddlePre,
    #[serde(rename = "PostProcess")]
    post: PaddlePost,
}

#[derive(serde::Deserialize)]
struct PaddlePre {
    transform_ops: Vec<serde_yaml::Value>,
}

#[derive(serde::Deserialize)]
struct PaddlePost {
    character_dict: Vec<serde_yaml::Value>,
}

impl Ctc {
    /// DE·HTR: gray in 0..1 at 64 px, white padding to a multiple of its stride (its config.json).
    pub fn dehtr(model: &Path, config: &Path) -> Result<Self, String> {
        let c: DehtrConfig = json(config)?;
        Ok(Self {
            session: crate::runtime::session(model)?,
            height: c.image_height,
            channels: 1,
            mean: 0.0,
            std: 1.0,
            min_width: c.output_stride,
            max_width: c.max_width,
            multiple: c.output_stride,
            pad: 1.0,
            chars: std::iter::once(String::new())
                .chain(c.alphabet.chars().map(String::from))
                .collect(),
            reverse: false,
            // It has nearly three times the steps for the same line.
            rereads: false,
        })
    }

    /// PaddleOCR's recognizers: RGB scaled to -1..1, at least as wide as the training shape,
    /// zero padding; their dictionary plus a space follows the blank (their inference.yml).
    /// `reverse` for Arabic script, which they read in visual order.
    pub fn paddle(model: &Path, config: &Path, reverse: bool) -> Result<Self, String> {
        let c: PaddleConfig =
            serde_yaml::from_slice(&std::fs::read(config).map_err(err)?).map_err(err)?;
        let shape: Vec<u32> = c
            .pre
            .transform_ops
            .iter()
            .find_map(|op| {
                op.get("RecResizeImg")?
                    .get("image_shape")?
                    .as_sequence()
                    .cloned()
            })
            .ok_or("no image shape in the recognizer's configuration")?
            .iter()
            .filter_map(|v| v.as_u64().map(|v| v as u32))
            .collect();
        let [_, height, width] = shape[..] else {
            return Err("unexpected image shape".into());
        };
        // Plain YAML scalars: digits and `true` arrive as numbers and booleans.
        let chars = c.post.character_dict.iter().map(|v| match v {
            serde_yaml::Value::String(s) => s.clone(),
            other => serde_yaml::to_string(other)
                .unwrap_or_default()
                .trim()
                .to_owned(),
        });
        Ok(Self {
            session: crate::runtime::session(model)?,
            height,
            channels: 3,
            mean: 0.5,
            std: 0.5,
            min_width: width,
            max_width: 3200,
            multiple: 1,
            pad: 0.0,
            chars: std::iter::once(String::new())
                .chain(chars)
                .chain([" ".to_owned()])
                .collect(),
            reverse,
            rereads: true,
        })
    }

    /// The text and its confidence: the geometric mean of the probabilities of its characters.
    /// A line that lost letters is read once more, drawn wider.
    pub fn read(&mut self, image: &Pixmap) -> Result<(String, f64), String> {
        let first = self.read_once(image, 1.0)?;
        if !self.rereads || first.unread < most_unread(&first.text, first.inked) {
            return Ok((first.text, first.confidence));
        }
        let second = self.read_once(image, WIDER).ok();
        let best = fuller(first, second);
        Ok((best.text, best.confidence))
    }

    /// Like `read`, for a line of print: its letters are wide enough for one pass.
    pub fn read_print(&mut self, image: &Pixmap) -> Result<(String, f64), String> {
        let reading = self.read_once(image, 1.0)?;
        Ok((reading.text, reading.confidence))
    }

    /// Reads the ink scaled to the model's height, its width `stretch` times what that gives.
    fn read_once(&mut self, image: &Pixmap, stretch: f32) -> Result<Reading, String> {
        let (x0, y0, w, h) = ink_bounds(image, INK).ok_or(NO_INK)?;
        let margin = (h as f32 * MARGIN).round() as u32;
        let (x0, y0) = (x0.saturating_sub(margin), y0.saturating_sub(margin));
        let w = (w + 2 * margin).min(image.width() - x0);
        let h = (h + 2 * margin).min(image.height() - y0);
        let width = ((w as f32 * self.height as f32 / h as f32 * stretch).ceil() as u32)
            .clamp(1, self.max_width);
        let gray = gray_scaled(image, (x0, y0, w, h), width, self.height)?;
        let full = width.max(self.min_width).div_ceil(self.multiple) * self.multiple;
        let (rows, cols) = (self.height as usize, full as usize);
        let mut data = vec![self.pad; self.channels * rows * cols];
        for plane in data.chunks_mut(rows * cols) {
            for y in 0..rows {
                for x in 0..width as usize {
                    plane[y * cols + x] = (gray[y * width as usize + x] - self.mean) / self.std;
                }
            }
        }
        let shape = [1, self.channels, rows, cols];
        let (shape, scores) = crate::runtime::run(&mut self.session, shape, data)?;
        let (steps, classes) = match shape[..] {
            [1, t, c] | [t, 1, c] => (t, c),
            _ => return Err(format!("unexpected output shape {shape:?}")),
        };
        let (mut text, confidence, read) = decode(&scores, steps, classes, &self.chars);
        if self.reverse {
            text = reading_order(&text);
        }
        let columns = ink_columns(&gray, width as usize);
        let unread = unread(&columns, &read, cols as f32 / steps.max(1) as f32);
        let inked = columns.iter().filter(|ink| **ink).count() as f32;
        Ok(Reading {
            text,
            confidence,
            unread: unread / (self.height as f32 * stretch),
            inked: inked / (self.height as f32 * stretch),
        })
    }
}

struct Reading {
    text: String,
    confidence: f64,
    /// The widest ink without a character, times the line's height.
    unread: f32,
    /// The width of all ink, measured the same way.
    inked: f32,
}

/// How much ink may stay unread beside `text`, which was read from ink `inked` wide.
fn most_unread(text: &str, inked: f32) -> f32 {
    let square = |c: &char| matches!(c, '\u{3040}'..='\u{30ff}' | '\u{3400}'..='\u{9fff}' | '\u{ac00}'..='\u{d7af}');
    let letters = || text.chars().filter(|c| !c.is_whitespace());
    let count = letters().count();
    if letters().filter(square).count() * 2 > count {
        (UNREAD_CHARACTERS * inked / count as f32).clamp(UNREAD, UNREAD_SQUARE)
    } else {
        UNREAD
    }
}

/// The second reading when it found more, else the first.
fn fuller(first: Reading, second: Option<Reading>) -> Reading {
    match second {
        Some(second) if second.text.chars().count() > first.text.chars().count() => second,
        _ => first,
    }
}

/// Which columns of a line have ink.
fn ink_columns(gray: &[f32], width: usize) -> Vec<bool> {
    let mut columns = vec![false; width];
    for row in gray.chunks(width) {
        for (column, gray) in columns.iter_mut().zip(row) {
            *column |= *gray < INK as f32 / 255.0;
        }
    }
    columns
}

/// The most ink, in pixels, between two characters; `step` pixels belong to each step in `read`.
fn unread(columns: &[bool], read: &[bool], step: f32) -> f32 {
    let (mut most, mut run) = (0.0f32, 0.0);
    for (i, read) in read.iter().enumerate() {
        let from = ((i as f32 * step) as usize).min(columns.len());
        let to = (((i + 1) as f32 * step) as usize).min(columns.len());
        let ink = columns[from..to].iter().filter(|ink| **ink).count();
        if *read {
            run = 0.0;
        } else if ink as f32 >= step / 4.0 {
            run += step;
        }
        most = most.max(run);
    }
    most
}

/// Greedy CTC: the best class per step, repeats merged, blanks dropped; with the confidence and
/// which steps gave a character. The scores may be probabilities (PaddleOCR) or logits (DE·HTR).
fn decode(
    scores: &[f32],
    steps: usize,
    classes: usize,
    chars: &[String],
) -> (String, f64, Vec<bool>) {
    let first = &scores[..classes.min(scores.len())];
    let probabilities =
        first.iter().all(|v| *v >= 0.0) && (first.iter().sum::<f32>() - 1.0).abs() < 0.01;
    let mut text = String::new();
    let (mut log_sum, mut count) = (0.0f64, 0usize);
    let mut previous = usize::MAX;
    let mut read = Vec::with_capacity(steps);
    for row in scores.chunks(classes).take(steps) {
        let (best, top) = row
            .iter()
            .copied()
            .enumerate()
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .unwrap_or((0, 0.0));
        read.push(best != 0);
        if best != 0 {
            let p = if probabilities {
                top
            } else {
                1.0 / row.iter().map(|v| (v - top).exp()).sum::<f32>()
            };
            log_sum += f64::from(p.max(1e-9)).ln();
            count += 1;
            if best != previous {
                text.push_str(chars.get(best).map_or("", String::as_str));
            }
        }
        previous = best;
    }
    let confidence = match count {
        0 => 0.0,
        n => (log_sum / n as f64).exp(),
    };
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    (text, confidence, read)
}

/// Visual order to reading order for right-to-left text, as PaddleOCR does: the characters turn
/// around, while runs of Latin letters, digits and their punctuation keep their own order.
fn reading_order(text: &str) -> String {
    let keeps = |c: char| c.is_ascii_alphanumeric() || " :*./%+-".contains(c);
    let chars: Vec<char> = text.chars().collect();
    let parts = chars.chunk_by(|a, b| keeps(*a) && keeps(*b));
    parts.rev().flatten().collect()
}

/// Both line recognizers: DE·HTR when German is among the languages, PP-OCRv6 for the others;
/// with both, the more confident reading wins.
pub struct TextModel {
    german: Ctc,
    latin: Ctc,
}

impl TextModel {
    pub fn load(dir: &Path) -> Result<Self, String> {
        Ok(Self {
            german: Ctc::dehtr(&dir.join("dehtr.onnx"), &dir.join("dehtr.json"))?,
            latin: Ctc::paddle(&dir.join("ppocr.onnx"), &dir.join("ppocr.yml"), false)?,
        })
    }

    /// Printed text, which only the second model was trained on.
    pub fn read_print(&mut self, image: &Pixmap) -> Result<(String, f64), String> {
        self.latin.read_print(image)
    }

    pub fn recognize(&mut self, image: &Pixmap, langs: &str) -> Result<(String, f64), String> {
        let langs = crate::builtin::languages_in(langs);
        let german = langs.iter().any(|l| l.code == "de");
        let latin = langs.iter().any(|l| l.model == "text" && l.code != "de");
        let mut best = (String::new(), 0.0);
        if german {
            best = self.german.read(image)?;
        }
        if latin || !german {
            let other = self.latin.read(image)?;
            if !german || other.1 >= best.1 {
                best = other;
            }
        }
        Ok(best)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chars() -> Vec<String> {
        ["", "a", "b", " "].iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn ctc_merges_repeats_and_drops_blanks() {
        // Steps: a a blank a b blank (probabilities over blank, a, b, space).
        let rows = [
            [0.1, 0.8, 0.05, 0.05],
            [0.1, 0.8, 0.05, 0.05],
            [0.9, 0.05, 0.03, 0.02],
            [0.1, 0.8, 0.05, 0.05],
            [0.1, 0.1, 0.7, 0.1],
            [0.9, 0.05, 0.03, 0.02],
        ];
        let flat: Vec<f32> = rows.iter().flatten().copied().collect();
        let (text, confidence, read) = decode(&flat, 6, 4, &chars());
        assert_eq!(text, "aab");
        assert_eq!(read, [true, true, false, true, true, false]);
        let expected = (0.8f64.ln() * 3.0 + 0.7f64.ln()) / 4.0;
        assert!((confidence - expected.exp()).abs() < 1e-6);
    }

    #[test]
    fn logits_become_probabilities() {
        // Equal logits for a and b: just under half each, whichever wins.
        let flat = [0.0, 5.0, 5.0, -10.0];
        let (_, confidence, _) = decode(&flat, 1, 4, &chars());
        let expected = 1.0 / (2.0 + (-5.0f64).exp() + (-15.0f64).exp());
        assert!((confidence - expected).abs() < 1e-6);
    }

    #[test]
    fn arabic_turns_around_but_numbers_do_not() {
        // Visual order, left to right: "123", a space, then ب ا.
        assert_eq!(reading_order("123 با"), "اب123 ");
        assert_eq!(reading_order("abc"), "abc");
    }

    #[test]
    fn spaces_are_collapsed() {
        let rows = [
            [0.0, 0.0, 0.0, 1.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
            [0.0, 0.0, 0.0, 1.0],
        ];
        let flat: Vec<f32> = rows.iter().flatten().copied().collect();
        assert_eq!(decode(&flat, 4, 4, &chars()).0, "a");
    }
    #[test]
    fn ink_without_characters_is_measured_across_spaces() {
        // Six steps of 8 pixels: ink everywhere but in the third.
        let columns: Vec<bool> = (0..48).map(|x| !(16..24).contains(&x)).collect();
        let read = |steps: [u8; 6]| unread(&columns, &steps.map(|s| s == 1), 8.0);
        assert_eq!(read([1, 1, 0, 1, 1, 1]), 0.0);
        assert_eq!(read([1, 0, 0, 0, 0, 1]), 24.0);
        assert_eq!(read([0, 0, 0, 0, 0, 0]), 40.0);
        // A line shorter than the model's input: the padding has no ink.
        assert_eq!(unread(&columns[..8], &[true, false, false], 8.0), 0.0);
    }

    #[test]
    fn columns_with_ink_are_dark_somewhere() {
        let gray = [1.0, 0.2, 1.0, 1.0, 1.0, 0.9, 1.0, 0.0];
        assert_eq!(ink_columns(&gray, 4), [false, true, false, true]);
    }

    #[test]
    fn a_second_reading_only_replaces_a_shorter_one() {
        let reading = |text: &str| Reading {
            text: text.into(),
            confidence: 0.9,
            unread: 0.0,
            inked: 0.0,
        };
        let best = |first, second: Option<&str>| fuller(reading(first), second.map(reading)).text;
        assert_eq!(best("the", Some("the lost words")), "the lost words");
        assert_eq!(best("für", Some("fur")), "für");
        assert_eq!(best("kept", Some("")), "kept");
        assert_eq!(best("kept", None), "kept");
    }

    #[test]
    fn square_characters_may_leave_more_steps_empty() {
        assert_eq!(most_unread("the lost words", 6.0), UNREAD);
        assert_eq!(most_unread("", 6.0), UNREAD);
        assert_eq!(most_unread("今天的物理课 2", 6.0), UNREAD_SQUARE);
        assert_eq!(most_unread("오늘 수업", 3.5), UNREAD_SQUARE);
        // Mostly Latin letters.
        assert_eq!(most_unread("今天 Chapter 3", 6.0), UNREAD);
        // Written so narrowly that characters get lost as letters do.
        assert_eq!(most_unread("今天的物理课 2", 1.8), UNREAD);
        assert!((most_unread("今天的物理课 2", 2.8) - 0.88).abs() < 0.01);
    }
}
