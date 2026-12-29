mod annot;
mod arrange;
mod content;
mod engine;
mod export;
mod file;
mod layers;
mod merge;
mod overlay;
mod pictures;
mod scans;
#[cfg(test)]
mod testpdf;
mod tree;

pub use annot::{
    Additions, INK_STEPS, PageBookmark, PageInk, PlacedObject, ReadLine, Saved, add_bookmarks,
    flatten, read_notes, read_saved, write_annotations,
};
pub use arrange::{append_pages, arrange_pages};
pub use engine::{engine, pdfium_status};
pub use export::{
    bookmarks_by_page, document_bookmarks, document_items, ink_by_page, objects_by_page,
    page_areas, paper_pages,
};
pub use file::{PdfFile, PdfPainter};
pub use layers::{TextPage, add_layers, text_pages_in_place, text_pages_of_export};
pub use merge::{SheetSource, compose, merge};
pub use pictures::PdfImage;
pub use scans::scanned_pages;
pub use tree::first_page_size;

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
