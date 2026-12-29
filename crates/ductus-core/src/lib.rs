//! Coordinates are document units: CSS pixels (1/96 inch).

mod document;
mod hash;
mod history;
mod libraries;
mod memory;
mod page;
mod stroke;

/// A picture's PNG bytes, shared by the canvas and the threads that write files.
pub type Png = std::sync::Arc<[u8]>;

pub use document::{
    Bookmark, Document, Item, ItemRef, MAX_COORD, MAX_POINTS, MAX_SHEETS, Moment, sane_angle,
};
pub use hash::{IMAGE_PREFIX, fingerprints, fnv1a, parse_fingerprints, picture_name};
pub use history::{Command, History};
pub use libraries::library_paths;
pub use memory::release_freed_memory;
pub use page::{
    MARGIN_LINE, Orientation, PageBackground, PageKind, PageSettings, PaperSize, PatternStyle,
    Ruling, SHEET_GAP, STAFF_PERIOD, SheetEdit, SheetRect, UNITS_PER_MM, UNITS_PER_POINT,
    isometric_lines, sheet_at, stack_sheets, with_blank_after,
};
pub use stroke::{
    Image, InkPoint, LinePattern, MathBox, Rgba, Stroke, StrokeId, StrokeStyle, TextBox, Tool,
};
