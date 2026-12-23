//! Moving, turning, deleting and adding the pages of an open PDF, ink and all.

use super::{LibraryHandle, OpenKind, OpenPage, Result, lines_for_pdf, pdf_error};
use crate::engine::CanvasEngine;
use crate::ffi::qobject::SheetMove;
use ductus_core::{Document, Image, SheetEdit};
use ductus_format::RecognizedLine;
use std::collections::{BTreeMap, HashMap, HashSet};

/// Undo keeps at most this much of earlier files; the page's versions reach further back.
const MAX_KEPT: usize = 150 << 20;

/// The page's file as it was.
struct Step {
    file: Vec<u8>,
    /// The PDF a notes page was written over then, which has to stay on disk.
    pdf: Option<String>,
}

#[derive(Default)]
pub(super) struct SheetHistory {
    undo: Vec<Step>,
    redo: Vec<Step>,
}

impl SheetHistory {
    fn trim(&mut self) {
        let mut kept = 0;
        let mut fits = |step: &Step| {
            kept += step.file.len();
            kept <= MAX_KEPT
        };
        let count = self.undo.iter().rev().take_while(|s| fits(s)).count();
        self.undo.drain(..self.undo.len() - count);
    }

    fn pdfs(&self) -> Vec<String> {
        let steps = self.undo.iter().chain(&self.redo);
        steps.filter_map(|s| s.pdf.clone()).collect()
    }
}

/// A PNG after clockwise quarter turns.
fn turned_png(png: &[u8], turns: u8) -> Option<Vec<u8>> {
    let mut pixmap = tiny_skia::Pixmap::decode_png(png).ok()?;
    for _ in 0..turns % 4 {
        let (w, h) = (pixmap.width() as usize, pixmap.height() as usize);
        let mut next = tiny_skia::Pixmap::new(pixmap.height(), pixmap.width())?;
        let to = next.pixels_mut();
        for (i, &pixel) in pixmap.pixels().iter().enumerate() {
            let (x, y) = (i % w, i / w);
            to[x * h + (h - 1 - y)] = pixel;
        }
        pixmap = next;
    }
    pixmap.encode_png().ok()
}

/// Arranges the document and returns the pictures that were turned with their sheets.
fn arrange(
    doc: &mut Document,
    edits: &[SheetEdit],
    picture: &dyn Fn(&str) -> Option<Vec<u8>>,
) -> BTreeMap<String, Vec<u8>> {
    let mut pictures = BTreeMap::new();
    doc.rearrange(edits, |image: &Image, turns| {
        let turned = picture(&image.source).and_then(|png| turned_png(&png, turns));
        match turned {
            Some(png) => {
                let name = ductus_core::picture_name(&png);
                pictures.insert(name.clone(), png);
                name
            }
            None => image.source.clone(),
        }
    });
    pictures
}

/// Lines that only moved keep the text read from them.
fn moved_lines(
    before: &Document,
    after: &Document,
    recognized: &[RecognizedLine],
) -> Vec<RecognizedLine> {
    if recognized.is_empty() {
        return Vec::new();
    }
    let ids = |doc: &Document, line: &ductus_hwr::InkLine| {
        let mut ids: Vec<u64> = line
            .strokes
            .iter()
            .map(|&i| doc.strokes()[i].id.0)
            .collect();
        ids.sort_unstable();
        ids
    };
    let read: HashMap<&str, &RecognizedLine> =
        recognized.iter().map(|l| (l.key.as_str(), l)).collect();
    let old: HashMap<Vec<u64>, &RecognizedLine> = ductus_hwr::find_lines(before.strokes())
        .iter()
        .filter_map(|line| Some((ids(before, line), *read.get(line.key.as_str())?)))
        .collect();
    ductus_hwr::find_lines(after.strokes())
        .iter()
        .filter_map(|line| {
            let was = *old.get(&ids(after, line))?;
            let r = line.rect;
            // A turned line reads differently.
            let same =
                (was.rect.2 - r.width()).abs() < 1.0 && (was.rect.3 - r.height()).abs() < 1.0;
            same.then(|| RecognizedLine {
                key: line.key.clone(),
                rect: (r.x0, r.y0, r.width(), r.height()),
                ..was.clone()
            })
        })
        .collect()
}

impl LibraryHandle {
    /// The controller saved the page before, so its file is current.
    pub fn arrange_sheets(&mut self, canvas: &CanvasEngine, sheets: Vec<SheetMove>) -> Result<()> {
        self.saver.wait();
        let Some(path) = self.open.as_ref().map(|o| o.path.clone()) else {
            return Ok(());
        };
        let count = canvas.canvas().document().pdf_sheets().len();
        let edits: Vec<SheetEdit> = sheets
            .iter()
            .map(|s| SheetEdit {
                from: s.from as usize,
                turns: s.turns % 4,
                blank: s.blank,
            })
            .collect();
        let kept: HashSet<usize> = edits.iter().filter(|e| !e.blank).map(|e| e.from).collect();
        if edits.iter().any(|e| e.from >= count) || kept.is_empty() {
            return Err(ductus_format::Error::Invalid(
                "The PDF doesn't have these pages.".into(),
            ));
        }
        let (step, updated) = self.arranged(canvas, &edits)?;
        // Deleted pages can always be found among the versions.
        if kept.len() < count {
            self.library.keep_version(&path)?;
        }
        self.write_file(&path, &updated)?;
        let mut history = self
            .open
            .as_mut()
            .map(|o| std::mem::take(&mut o.sheets))
            .unwrap_or_default();
        history.undo.push(step);
        history.redo.clear();
        history.trim();
        self.tidy_pdfs(&path, &history);
        self.next_sheets = history;
        Ok(())
    }

    /// The page's file as it is and as it becomes.
    fn arranged(&self, canvas: &CanvasEngine, edits: &[SheetEdit]) -> Result<(Step, Vec<u8>)> {
        let Some(open) = &self.open else {
            return Err(ductus_format::Error::Invalid("No page is open.".into()));
        };
        let (path, doc) = (open.path.as_str(), canvas.canvas().document());
        match &open.kind {
            OpenKind::Pdf { recognized } => {
                let mut after = doc.clone();
                let picture = |name: &str| Some(canvas.canvas().picture_bytes(name)?.to_vec());
                let pictures = arrange(&mut after, edits, &picture);
                let picture = |name: &str| pictures.get(name).cloned().or_else(|| picture(name));
                let recognized = moved_lines(doc, &after, recognized);
                let file = self.library.read_pdf(path)?;
                let updated = ductus_pdf::strip_ductus_annotations(&file)
                    .and_then(|plain| ductus_pdf::arrange_pages(&plain, edits))
                    .and_then(|plain| {
                        let sheets = ductus_core::stack_sheets(after.pdf_sheets());
                        let additions = ductus_pdf::Additions {
                            ink: &ductus_pdf::ink_by_page(&after),
                            objects: &ductus_pdf::objects_by_page(&after, &picture),
                            lines: &lines_for_pdf(&after, &recognized),
                            bookmarks: &ductus_pdf::bookmarks_by_page(&after, &sheets),
                            text_layer: &[],
                        };
                        ductus_pdf::write_annotations(&plain, &additions)
                    })
                    .map_err(pdf_error);
                updated.map(|updated| (Step { file, pdf: None }, updated))
            }
            OpenKind::Svg {
                pdf: Some(name), ..
            } => {
                let file = std::fs::read(self.library.page_file(path))?;
                let mut page = ductus_format::read_page(&String::from_utf8_lossy(&file))?;
                page.document.set_pdf_sheets(doc.pdf_sheets().to_vec());
                let before = page.document.clone();
                let old = page.pictures.clone();
                let turned = arrange(&mut page.document, edits, &|name| old.get(name).cloned());
                page.pictures.extend(turned);
                let used: HashSet<&str> = page
                    .document
                    .images()
                    .iter()
                    .map(|i| i.source.as_str())
                    .collect();
                page.pictures.retain(|name, _| used.contains(name.as_str()));
                page.recognized = moved_lines(&before, &page.document, &page.recognized);
                let source = self.library.read_page_pdf(path, name)?;
                let arranged = ductus_pdf::arrange_pages(&source, edits).map_err(pdf_error)?;
                page.pdf = Some(self.library.add_page_pdf(path, &arranged)?);
                let step = Step {
                    file,
                    pdf: Some(name.clone()),
                };
                Ok((step, ductus_format::write_page(&page).into_bytes()))
            }
            OpenKind::Svg { pdf: None, .. } => Err(ductus_format::Error::Invalid(
                "Only pages with a PDF can be arranged.".into(),
            )),
        }
    }

    fn write_file(&mut self, path: &str, bytes: &[u8]) -> Result<()> {
        if super::is_pdf_path(path) {
            return self.library.save_pdf(path, bytes);
        }
        let page = ductus_format::read_page(&String::from_utf8_lossy(bytes))?;
        self.library.prepare_page_save(path, &page.id).write(bytes)
    }

    /// Left-over files do no harm, so a failure is no reason to stop.
    fn tidy_pdfs(&self, path: &str, history: &SheetHistory) {
        if !super::is_pdf_path(path) {
            let _ = self.library.drop_unused_page_pdfs(path, &history.pdfs());
        }
    }

    pub fn undo_sheets(&mut self, redo: bool) -> Result<()> {
        self.saver.wait();
        let Some(OpenPage {
            path, kind, sheets, ..
        }) = &mut self.open
        else {
            return Ok(());
        };
        let path = path.clone();
        let stack = if redo { &sheets.redo } else { &sheets.undo };
        let Some(bytes) = stack.last().map(|step| step.file.clone()) else {
            return Ok(());
        };
        let (file, pdf) = match kind {
            OpenKind::Pdf { .. } => (self.library.read_pdf(&path)?, None),
            OpenKind::Svg { pdf, .. } => {
                (std::fs::read(self.library.page_file(&path))?, pdf.clone())
            }
        };
        let mut history = std::mem::take(sheets);
        self.write_file(&path, &bytes)?;
        let now = Step { file, pdf };
        if redo {
            history.redo.pop();
            history.undo.push(now);
        } else {
            history.undo.pop();
            history.redo.push(now);
        }
        self.next_sheets = history;
        Ok(())
    }

    fn sheet_history(&self) -> Option<&SheetHistory> {
        self.open.as_ref().map(|o| &o.sheets)
    }

    pub fn can_undo_sheets(&self) -> bool {
        self.sheet_history().is_some_and(|h| !h.undo.is_empty())
    }

    pub fn can_redo_sheets(&self) -> bool {
        self.sheet_history().is_some_and(|h| !h.redo.is_empty())
    }

    /// Once the page is written on, going forward again would lose that.
    pub fn drop_sheet_redo(&mut self) {
        if let Some(open) = &mut self.open {
            open.sheets.redo.clear();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ductus_core::{InkPoint, PageSettings, Stroke, StrokeId, StrokeStyle, with_blank_after};

    #[test]
    fn pictures_turn_clockwise() {
        let mut pixmap = tiny_skia::Pixmap::new(2, 1).unwrap();
        let red = tiny_skia::PremultipliedColorU8::from_rgba(255, 0, 0, 255).unwrap();
        pixmap.pixels_mut()[0] = red;
        let turned = turned_png(&pixmap.encode_png().unwrap(), 1).unwrap();
        let turned = tiny_skia::Pixmap::decode_png(&turned).unwrap();
        assert_eq!((turned.width(), turned.height()), (1, 2));
        assert_eq!(turned.pixels()[0], red);
        let back = turned_png(&turned.encode_png().unwrap(), 3).unwrap();
        assert_eq!(tiny_skia::Pixmap::decode_png(&back).unwrap(), pixmap);
    }

    #[test]
    fn read_lines_move_with_their_sheet() {
        let word = |y: f64| Stroke {
            id: StrokeId(0),
            style: StrokeStyle::default(),
            points: (0..20)
                .map(|i| InkPoint {
                    x: 50.0 + f64::from(i) * 5.0,
                    y: y + f64::from(i % 2) * 15.0,
                    pressure: 0.5,
                    tilt_x: 0.0,
                    tilt_y: 0.0,
                    t: 0,
                })
                .collect(),
        };
        let mut before =
            Document::with_contents(PageSettings::default(), [word(50.0), word(550.0)]);
        before.set_pdf_sheets(vec![(400.0, 500.0); 2]);
        let recognized: Vec<RecognizedLine> = ductus_hwr::find_lines(before.strokes())
            .into_iter()
            .zip(["one", "two"])
            .map(|(line, text)| RecognizedLine {
                key: line.key,
                text: text.into(),
                rect: (
                    line.rect.x0,
                    line.rect.y0,
                    line.rect.width(),
                    line.rect.height(),
                ),
                lang: None,
            })
            .collect();
        assert_eq!(recognized.len(), 2);
        let mut after = before.clone();
        let mut edits = with_blank_after(2, 0);
        edits[2].turns = 1;
        after.rearrange(&edits[1..], |i, _| i.source.clone());
        // The first sheet is gone and the second turned.
        assert!(moved_lines(&before, &after, &recognized).is_empty());
        let mut after = before.clone();
        after.rearrange(&with_blank_after(2, 0), |i, _| i.source.clone());
        let moved = moved_lines(&before, &after, &recognized);
        let at: Vec<_> = moved.iter().map(|l| (l.text.as_str(), l.rect.1)).collect();
        assert_eq!(
            at,
            [
                ("one", recognized[0].rect.1),
                ("two", recognized[1].rect.1 + 524.0)
            ]
        );
    }
}
