//! Moving, turning, deleting and adding the pages of an open PDF, ink and all.

use super::{LibraryHandle, OpenKind, OpenPage, Result, is_pdf_path, pdf_error, place, write_pdf};
use crate::engine::CanvasEngine;
use crate::ffi::qobject::SheetMove;
use ductus_canvas::{Canvas, KeptPage};
use ductus_core::{Document, InkPoint, Item, MAX_SHEETS, Png, SheetEdit};
use ductus_format::{Error, RecognizedLine};
use std::collections::{HashMap, HashSet};

/// Undo keeps at most this much of earlier files; the page's versions reach further back.
const MAX_KEPT: usize = 150 << 20;

/// The page's file as it was.
struct Step {
    file: Vec<u8>,
    /// The PDF a notes page was written over then, which has to stay on disk.
    pdf: Option<String>,
    /// The same page with its own undo steps, so undoing goes on where it was then.
    page: Option<KeptPage>,
}

impl Step {
    /// Roughly the memory it takes.
    fn size(&self) -> usize {
        let strokes = self.page.iter().flat_map(|p| p.document().strokes());
        let points: usize = strokes.map(|s| s.points.len()).sum();
        self.file.len() + points * size_of::<InkPoint>()
    }
}

#[derive(Default)]
pub(super) struct SheetHistory {
    undo: Vec<Step>,
    redo: Vec<Step>,
    /// What was recorded on the canvas when the page was loaded.
    recorded: u64,
}

/// What is about to be loaded again, and how it came about.
pub(super) struct NextSheets {
    path: String,
    history: SheetHistory,
    change: Change,
}

enum Change {
    Arranged,
    Undone(Option<KeptPage>),
    Redone(Option<KeptPage>),
}

impl NextSheets {
    /// Takes the page the canvas still shows into the history and loads its successor.
    pub fn load(self, path: &str, canvas: &mut Canvas, doc: Document) -> SheetHistory {
        if self.path != path {
            canvas.load_document(doc);
            return SheetHistory::default();
        }
        let mut history = self.history;
        let mut left = canvas.take_page();
        let (stack, next) = match self.change {
            Change::Arranged => {
                left.forget_redo();
                (&mut history.undo, None)
            }
            Change::Undone(page) => (&mut history.redo, page),
            Change::Redone(page) => (&mut history.undo, page),
        };
        if let Some(step) = stack.last_mut() {
            step.page = Some(left);
        }
        match next {
            Some(page) => canvas.load_kept(page),
            None => canvas.load_document(doc),
        }
        history.recorded = canvas.recorded();
        history.trim();
        history
    }
}

impl SheetHistory {
    fn trim(&mut self) {
        let mut kept = 0;
        let mut fits = |step: &Step| {
            kept += step.size();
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

/// The pages of another PDF, which the edits number after the ones there.
#[derive(Default)]
struct Added {
    /// The first of them once they are in place.
    at: usize,
    pdf: Vec<u8>,
    sizes: Vec<(f64, f64)>,
    ink: Vec<ductus_pdf::PageInk>,
    objects: Vec<ductus_pdf::PlacedObject>,
}

impl Added {
    fn append_to(&self, pdf: Vec<u8>) -> std::result::Result<Vec<u8>, ductus_pdf::Error> {
        if self.sizes.is_empty() {
            return Ok(pdf);
        }
        ductus_pdf::append_pages(&pdf, &self.pdf)
    }

    /// The document with its sheets arranged and what was written on the added ones, and the
    /// pictures that needs.
    fn place(&self, mut doc: Document, edits: &[SheetEdit]) -> (Document, HashMap<String, Png>) {
        doc.rearrange_with(edits, &self.sizes);
        let (mut ink, mut objects) = (self.ink.clone(), self.objects.clone());
        ink.iter_mut().for_each(|i| i.page += self.at);
        objects.iter_mut().for_each(|o| o.page += self.at);
        let pictures = objects.iter().filter_map(|o| match &o.item {
            Item::Image(image) => Some((image.source.clone(), o.png.clone())),
            _ => None,
        });
        let pictures = pictures.collect();
        // When it was written belongs to a recording that isn't here.
        let items = ductus_pdf::document_items(doc.pdf_sheets(), ink, objects);
        (doc.with(items.into_iter().map(|(item, _)| item)), pictures)
    }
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
                rect: place(r),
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
            return Err(Error::Invalid("The PDF doesn't have these pages.".into()));
        }
        // Deleted pages can always be found among the versions.
        self.rearrange(&path, canvas, &edits, None, kept.len() < count)
    }

    /// Adds the pages of the PDF at `file` after a sheet, with what Ductus wrote on them; returns
    /// how many they are.
    pub fn insert_pdf(&mut self, canvas: &CanvasEngine, file: &str, after: u32) -> Result<u32> {
        self.saver.wait();
        let Some(path) = self.open.as_ref().map(|o| o.path.clone()) else {
            return Ok(0);
        };
        let count = canvas.canvas().document().pdf_sheets().len();
        let (saved, plain) = ductus_pdf::read_saved(std::fs::read(file)?).map_err(pdf_error)?;
        let sizes = super::open_pdf(plain.clone())?.page_sizes().to_vec();
        if count + sizes.len() > MAX_SHEETS {
            return Err(Error::Invalid(format!(
                "A page can't have more than {MAX_SHEETS} PDF pages."
            )));
        }
        let at = (after as usize + 1).min(count);
        let mut edits: Vec<SheetEdit> = (0..count).map(SheetEdit::keep).collect();
        edits.splice(at..at, (count..count + sizes.len()).map(SheetEdit::keep));
        let added = Added {
            at,
            pdf: plain,
            ink: saved.ink,
            objects: saved.objects,
            sizes,
        };
        let pages = added.sizes.len() as u32;
        self.rearrange(&path, canvas, &edits, Some(added), false)?;
        Ok(pages)
    }

    fn rearrange(
        &mut self,
        path: &str,
        canvas: &CanvasEngine,
        edits: &[SheetEdit],
        added: Option<Added>,
        keep_version: bool,
    ) -> Result<()> {
        let path = path.to_owned();
        let (step, updated) = self.arranged(canvas, edits, added)?;
        if keep_version {
            self.library.keep_version(&path)?;
        }
        self.write_file(&path, &updated)?;
        let open = self.open.as_mut();
        let mut history = open.map_or_else(Default::default, |o| std::mem::take(&mut o.sheets));
        history.undo.push(step);
        history.redo.clear();
        history.trim();
        self.tidy_pdfs(&path, &history);
        self.next_sheets = Some(NextSheets {
            path,
            history,
            change: Change::Arranged,
        });
        Ok(())
    }

    /// The page's file as it is and as it becomes.
    fn arranged(
        &self,
        canvas: &CanvasEngine,
        edits: &[SheetEdit],
        added: Option<Added>,
    ) -> Result<(Step, Vec<u8>)> {
        let added = added.unwrap_or_default();
        let Some(open) = &self.open else {
            return Err(Error::Invalid("No page is open.".into()));
        };
        let (path, doc) = (open.path.as_str(), canvas.canvas().document());
        match &open.kind {
            OpenKind::Pdf { .. } => {
                let mut after = doc.clone();
                let (with_items, pictures) = added.place(after, edits);
                after = with_items;
                let picture = |name: &str| {
                    let there = canvas.canvas().picture_bytes(name);
                    there.or_else(|| pictures.get(name).cloned())
                };
                let recognized = moved_lines(doc, &after, &open.recognized);
                let file = self.library.read_pdf(path)?;
                let arranged = ductus_pdf::read_saved(file.clone())
                    .and_then(|(_, plain)| added.append_to(plain))
                    .and_then(|all| ductus_pdf::arrange_pages(&all, edits))
                    .map_err(pdf_error)?;
                let updated = write_pdf(&arranged, &after, &recognized, &picture, &[])?;
                let step = Step {
                    file,
                    pdf: None,
                    page: None,
                };
                Ok((step, updated))
            }
            OpenKind::Svg {
                pdf: Some(name), ..
            } => {
                let file = std::fs::read(self.library.page_file(path))?;
                let mut page = ductus_format::read_page(&String::from_utf8_lossy(&file))?;
                page.document.set_pdf_sheets(doc.pdf_sheets().to_vec());
                let before = page.document.clone();
                let (with_items, pictures) = added.place(page.document, edits);
                page.document = with_items;
                page.pictures.extend(pictures);
                page.recognized = moved_lines(&before, &page.document, &page.recognized);
                let source = self.library.read_page_pdf(path, name)?;
                let arranged = added
                    .append_to(source)
                    .and_then(|all| ductus_pdf::arrange_pages(&all, edits))
                    .map_err(pdf_error)?;
                page.pdf = Some(self.library.add_page_pdf(path, &arranged)?);
                let step = Step {
                    file,
                    pdf: Some(name.clone()),
                    page: None,
                };
                Ok((step, ductus_format::write_page(&page).into_bytes()))
            }
            OpenKind::Svg { pdf: None, .. } => Err(Error::Invalid(
                "Only pages with a PDF can be arranged.".into(),
            )),
        }
    }

    fn write_file(&mut self, path: &str, bytes: &[u8]) -> Result<()> {
        if is_pdf_path(path) {
            return self.library.save_pdf(path, bytes);
        }
        let page = ductus_format::read_page(&String::from_utf8_lossy(bytes))?;
        self.library.prepare_page_save(path, &page.id).write(bytes)
    }

    /// Left-over files do no harm, so a failure is no reason to stop.
    fn tidy_pdfs(&self, path: &str, history: &SheetHistory) {
        if !is_pdf_path(path) {
            let _ = self.library.drop_unused_page_pdfs(path, &history.pdfs());
        }
    }

    pub fn undo_sheets(&mut self, redo: bool) -> Result<()> {
        self.saver.wait();
        let Some(OpenPage {
            path, kind, sheets, ..
        }) = &self.open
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
        // Taken only once nothing can go wrong: a full disk must not cost the undo steps.
        self.write_file(&path, &bytes)?;
        let open = self.open.as_mut();
        let mut history = open.map_or_else(Default::default, |o| std::mem::take(&mut o.sheets));
        let now = Step {
            file,
            pdf,
            page: None,
        };
        let change = if redo {
            let page = history.redo.pop().and_then(|step| step.page);
            history.undo.push(now);
            Change::Redone(page)
        } else {
            let page = history.undo.pop().and_then(|step| step.page);
            history.redo.push(now);
            Change::Undone(page)
        };
        self.next_sheets = Some(NextSheets {
            path,
            history,
            change,
        });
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

    /// Once the page is written on, going forward again would lose that. Undoing and redoing
    /// ink on the way is no reason.
    pub fn drop_sheet_redo(&mut self, canvas: &CanvasEngine) {
        if let Some(open) = &mut self.open
            && open.sheets.recorded != canvas.canvas().recorded()
        {
            open.sheets.redo.clear();
        }
    }

    /// Links in the open page's earlier states follow a page that moved.
    pub fn relink_sheets(&mut self, before: &str, page: &str, from: &str, to: &str) {
        let Some(open) = &mut self.open else {
            return;
        };
        let steps = open.sheets.undo.iter_mut().chain(&mut open.sheets.redo);
        for kept in steps.filter_map(|s| s.page.as_mut()) {
            kept.rewrite_texts(&|markdown| {
                ductus_format::links::follow_move(markdown, before, page, from, to)
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ductus_core::{PageSettings, Stroke, StrokeId, StrokeStyle, with_blank_after};

    #[test]
    fn undo_steps_outlive_a_write_that_fails() {
        let dir = tempfile::tempdir().unwrap();
        let place = |name: &str| dir.path().join(name).to_string_lossy().into_owned();
        let mut handle = crate::library::open_library(&place("Notes"), &place("data")).unwrap();
        let mut canvas = crate::engine::new_canvas_engine();
        let page = handle.create_page("", "Page", &canvas).unwrap();
        handle.load_into(&page, &mut canvas).unwrap();
        let before = std::fs::read(handle.page_file(&page)).unwrap();
        let step = |file: &[u8]| Step {
            file: file.to_vec(),
            pdf: None,
            page: None,
        };
        let sheets = &mut handle.open.as_mut().unwrap().sheets;
        // Never written: it isn't a page.
        sheets.undo = vec![step(&before), step(b"no page")];
        assert!(handle.undo_sheets(false).is_err());
        assert_eq!(handle.sheet_history().unwrap().undo.len(), 2);
        assert_eq!(std::fs::read(handle.page_file(&page)).unwrap(), before);
    }

    #[test]
    fn read_lines_move_with_their_sheet() {
        let word = |y: f64| Stroke {
            id: StrokeId(0),
            style: StrokeStyle::default(),
            points: (0..20)
                .map(|i| InkPoint::at(50.0 + f64::from(i) * 5.0, y + f64::from(i % 2) * 15.0))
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
                rect: place(line.rect),
                lang: None,
            })
            .collect();
        assert_eq!(recognized.len(), 2);
        let mut after = before.clone();
        let mut edits = with_blank_after(2, 0);
        edits[2].turns = 1;
        after.rearrange(&edits[1..]);
        // The first sheet is gone and the second turned.
        assert!(moved_lines(&before, &after, &recognized).is_empty());
        let mut after = before.clone();
        after.rearrange(&with_blank_after(2, 0));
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
