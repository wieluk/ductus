//! Fixed-size pages from other apps, laid out as the sheets of one Ductus page.

use crate::{ImportedPage, Pictures};
use ductus_core::{
    Document, Item, Orientation, PageBackground, PageKind, PageSettings, PaperSize, UNITS_PER_MM,
    UNITS_PER_POINT, stack_sheets,
};
use ductus_format::Error;
use ductus_pdf::SheetSource;

/// One page of the other app; positions are relative to its top-left corner, in Ductus units.
#[derive(Default)]
pub(crate) struct Sheet {
    pub width: f64,
    pub height: f64,
    pub background: Option<PageBackground>,
    /// A page of one of the PDFs handed to `assemble`, as (file, page index).
    pub pdf: Option<(usize, usize)>,
    /// Bottom first.
    pub items: Vec<Item>,
}

/// Paper when every sheet is the same standard size without a PDF, else a PDF with blank pages.
pub(crate) fn assemble(
    name: String,
    sheets: Vec<Sheet>,
    pdfs: &[Vec<u8>],
    pictures: Pictures,
) -> Result<ImportedPage, Error> {
    let mut sizes: Vec<(f64, f64)> = sheets.iter().map(|s| (s.width, s.height)).collect();
    let first = sizes.first().copied();
    let uniform = sheets
        .iter()
        .all(|s| s.pdf.is_none() && Some((s.width, s.height)) == first);
    let paper = first.filter(|_| uniform).and_then(paper_kind);
    // Laid out like Ductus lays out its paper, so later sheets don't drift.
    if let Some(size) = paper.and_then(|kind| kind.sheet_size()) {
        sizes.fill(size);
    }
    let pdf = if paper.is_some() || sheets.is_empty() {
        None
    } else {
        let sources: Vec<SheetSource> = sheets
            .iter()
            .map(|s| match s.pdf {
                Some((file, index)) => SheetSource::Page { file, index },
                None => SheetSource::Blank {
                    width: s.width / UNITS_PER_POINT,
                    height: s.height / UNITS_PER_POINT,
                },
            })
            .collect();
        let pdf = ductus_pdf::compose(pdfs, &sources);
        Some(pdf.map_err(|e| Error::Invalid(e.to_string()))?)
    };
    let settings = PageSettings {
        kind: match (paper, &pdf) {
            (Some(kind), _) => kind,
            (None, Some(_)) => PageKind::Pdf,
            (None, None) => PageKind::Endless,
        },
        background: sheets.iter().find_map(|s| s.background).unwrap_or_default(),
    };

    let items = sheets
        .into_iter()
        .zip(stack_sheets(&sizes))
        .flat_map(|(sheet, (x, y, _, _))| sheet.items.into_iter().map(move |i| i.moved(x, y)));
    let mut document = Document::with_items(settings, items);
    if pdf.is_some() {
        document.set_pdf_sheets(sizes);
    }
    Ok(ImportedPage {
        name,
        document,
        pdf,
        pictures: pictures.0,
    })
}

fn paper_kind((w, h): (f64, f64)) -> Option<PageKind> {
    let close = |a: f64, b: f64| (a - b).abs() < 2.0 * UNITS_PER_MM;
    PaperSize::ALL.into_iter().find_map(|size| {
        let (pw, ph) = size.mm();
        let (pw, ph) = (pw * UNITS_PER_MM, ph * UNITS_PER_MM);
        let orientation = if close(w, pw) && close(h, ph) {
            Orientation::Portrait
        } else if close(w, ph) && close(h, pw) {
            Orientation::Landscape
        } else {
            return None;
        };
        Some(PageKind::Paper { size, orientation })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use ductus_core::{InkPoint, Stroke, StrokeId, StrokeStyle};

    fn sheet(width: f64, height: f64, y: f64) -> Sheet {
        let point = InkPoint::at(10.0, y);
        Sheet {
            width,
            height,
            items: vec![Item::Stroke(Stroke {
                id: StrokeId(0),
                style: StrokeStyle::default(),
                points: vec![point, point],
            })],
            ..Sheet::default()
        }
    }

    #[test]
    fn standard_sheets_become_paper() {
        let a4 = (595.28 * UNITS_PER_POINT, 841.89 * UNITS_PER_POINT);
        let page = assemble(
            "Notes".into(),
            vec![sheet(a4.0, a4.1, 5.0), sheet(a4.0, a4.1, 5.0)],
            &[],
            Pictures::default(),
        )
        .unwrap();
        assert!(page.pdf.is_none());
        assert!(matches!(
            page.document.settings().kind,
            PageKind::Paper {
                size: PaperSize::A4,
                orientation: Orientation::Portrait
            }
        ));
        let second = &page.document.strokes()[1].points[0];
        let sheet_top = page.document.sheets(0)[1].1;
        assert_eq!(second.y, sheet_top + 5.0);
    }

    #[test]
    fn odd_sizes_become_blank_pdf_pages() {
        let page = assemble(
            "Notes".into(),
            vec![sheet(400.0, 300.0, 0.0), sheet(200.0, 300.0, 0.0)],
            &[],
            Pictures::default(),
        )
        .unwrap();
        assert_eq!(page.document.settings().kind, PageKind::Pdf);
        assert_eq!(page.document.pdf_sheets(), [(400.0, 300.0), (200.0, 300.0)]);
        assert!(page.pdf.unwrap().starts_with(b"%PDF"));
        // The narrower sheet is centred under the wider one.
        assert_eq!(page.document.strokes()[1].points[0].x, 110.0);
    }
}
