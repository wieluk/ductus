//! Text read from the handwriting on a PDF, kept with its page so that search finds it.

use crate::content::numbers;
use crate::tree::{number_at, text_at};
use ductus_core::{fingerprints, parse_fingerprints};
use lopdf::{Dictionary, Document, Object, ObjectId, dictionary};

/// On a page: its lines. Other programs ignore it.
pub(super) const KEY_LINES: &[u8] = b"DuctusLines";

/// Text read from a line of ink, valid while that stays the same.
#[derive(Debug, Clone, PartialEq)]
pub struct ReadLine {
    pub page: usize,
    /// x, y, width and height on its page, in document units.
    pub rect: (f64, f64, f64, f64),
    pub points: usize,
    pub text: String,
    pub lang: Option<String>,
    /// A fingerprint of each stroke it was read from. Empty in files of earlier versions.
    pub ink: Vec<u64>,
}

/// Replaces what the page had.
pub(super) fn set_lines<'a>(page: &mut Dictionary, lines: impl Iterator<Item = &'a ReadLine>) {
    let lines: Vec<Object> = lines
        .map(|line| {
            let (x, y, w, h) = line.rect;
            let mut dict = dictionary! {
                "Text" => Object::string_literal(line.text.as_str()),
                "Box" => Object::string_literal(numbers(&[x, y, w, h])),
                "Points" => line.points as i64,
            };
            if let Some(lang) = &line.lang {
                dict.set("Lang", Object::string_literal(lang.as_str()));
            }
            if !line.ink.is_empty() {
                dict.set("Strokes", Object::string_literal(fingerprints(&line.ink)));
            }
            dict.into()
        })
        .collect();
    if lines.is_empty() {
        page.remove(KEY_LINES);
    } else {
        page.set(KEY_LINES, lines);
    }
}

/// Four numbers with spaces between them.
pub(super) fn parse_box(text: &str) -> Option<[f64; 4]> {
    let values: Vec<f64> = text
        .split_whitespace()
        .filter_map(|v| v.parse().ok())
        .collect();
    values.try_into().ok()
}

pub(super) fn read(doc: &Document, id: ObjectId, page: usize) -> Vec<ReadLine> {
    let Ok(lines) = doc
        .get_dictionary(id)
        .and_then(|d| d.get(KEY_LINES))
        .and_then(Object::as_array)
    else {
        return Vec::new();
    };
    let read = |line: &Object| {
        let line = line.as_dict().ok()?;
        let [x, y, w, h] = parse_box(&text_at(line, b"Box")?)?;
        Some(ReadLine {
            page,
            rect: (x, y, w, h),
            points: number_at(line, b"Points")? as usize,
            text: text_at(line, b"Text")?,
            lang: text_at(line, b"Lang"),
            ink: text_at(line, b"Strokes")
                .map(|s| parse_fingerprints(&s))
                .unwrap_or_default(),
        })
    };
    lines.iter().filter_map(read).collect()
}
