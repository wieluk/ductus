//! Text read from the handwriting on a PDF, kept with its page so that search finds it.

use super::{fmt, number, text};
use crate::Error;
use lopdf::{Dictionary, Document, Object, StringFormat};

/// On a page: its lines. Other programs ignore it.
pub(super) const KEY_LINES: &str = "DuctusLines";

/// Text read from a line of ink. The place and the number of points tell whether that ink is
/// still there.
#[derive(Debug, Clone, PartialEq)]
pub struct ReadLine {
    pub page: usize,
    /// x, y, width and height on its page, in document units.
    pub rect: (f64, f64, f64, f64),
    pub points: usize,
    pub text: String,
    pub lang: Option<String>,
}

fn string(s: &str) -> Object {
    Object::String(s.as_bytes().to_vec(), StringFormat::Literal)
}

/// Replaces what the page had.
pub(super) fn set_lines(page: &mut Dictionary, lines: &[&ReadLine]) {
    page.remove(KEY_LINES.as_bytes());
    if lines.is_empty() {
        return;
    }
    let lines = lines.iter().map(|line| {
        let (x, y, w, h) = line.rect;
        let mut dict = Dictionary::new();
        dict.set("Text", string(&line.text));
        dict.set("Box", string(&[x, y, w, h].map(fmt).join(" ")));
        dict.set("Points", Object::Integer(line.points as i64));
        if let Some(lang) = &line.lang {
            dict.set("Lang", string(lang));
        }
        Object::Dictionary(dict)
    });
    page.set(KEY_LINES, Object::Array(lines.collect()));
}

pub fn read_lines(bytes: &[u8]) -> Result<Vec<ReadLine>, Error> {
    // Most PDFs have none, and reading all of one takes a while.
    let key = KEY_LINES.as_bytes();
    if !bytes.windows(key.len()).any(|w| w == key) {
        return Ok(Vec::new());
    }
    let doc = Document::load_mem(bytes)?;
    let mut out = Vec::new();
    for (page, (_, id)) in doc.get_pages().into_iter().enumerate() {
        let Some(lines) = doc
            .get_dictionary(id)
            .ok()
            .and_then(|d| d.get(key).ok())
            .and_then(|l| l.as_array().ok())
        else {
            continue;
        };
        out.extend(lines.iter().filter_map(|line| {
            let line = line.as_dict().ok()?;
            let rect = line.get(b"Box").ok().and_then(text)?;
            let rect: Vec<f64> = rect.split(' ').filter_map(|v| v.parse().ok()).collect();
            let &[x, y, w, h] = &rect[..] else {
                return None;
            };
            Some(ReadLine {
                page,
                rect: (x, y, w, h),
                points: line.get(b"Points").ok().and_then(number)? as usize,
                text: line.get(b"Text").ok().and_then(text)?,
                lang: line.get(b"Lang").ok().and_then(text),
            })
        }));
    }
    Ok(out)
}
