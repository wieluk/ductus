mod annot;
mod arrange;
mod engine;
mod export;
mod file;
mod merge;
mod overlay;
mod pictures;
mod scans;
#[cfg(test)]
mod testpdf;

pub use annot::{
    Additions, PageBookmark, PageInk, PageObject, PlacedObject, ReadLine, add_bookmarks, flatten,
    read_bookmarks, read_ink, read_lines, read_objects, strip_ductus_annotations,
    write_annotations,
};
pub use arrange::arrange_pages;
pub use engine::{engine, pdfium_status};
pub use export::{
    bookmarks_by_page, document_bookmarks, document_objects, document_strokes, export_notes,
    ink_by_page, math_overlay, objects_by_page, page_areas,
};
pub use file::{PdfFile, PdfPainter};
pub use merge::{SheetSource, compose, merge};
pub use overlay::overlay_pages;
pub use pictures::{PagePicture, PdfImage, pictures_by_page};
pub use scans::{page_order, scanned_pages};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("PDF support is unavailable: {0}")]
    Unavailable(String),
    #[error("could not read the PDF: {0}")]
    Pdfium(#[from] pdfium_render::prelude::PdfiumError),
    #[error("could not edit the PDF: {0}")]
    Lopdf(#[from] lopdf::Error),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("{0}")]
    Invalid(String),
}
