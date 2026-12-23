//! Coordinates are document units: CSS pixels (1/96 inch).

mod document;
mod hash;
mod history;
mod memory;
mod page;
mod stroke;

pub use document::{Bookmark, Document, Item, ItemRef, MAX_COORD, MAX_POINTS};
pub use hash::{IMAGE_PREFIX, fnv1a, picture_name};
pub use history::{Command, History};
pub use memory::release_freed_memory;
pub use page::{
    MARGIN_LINE, Orientation, PageBackground, PageKind, PageSettings, PaperSize, PatternStyle,
    Ruling, SHEET_GAP, STAFF_PERIOD, SheetEdit, SheetRect, UNITS_PER_MM, UNITS_PER_POINT,
    isometric_lines, sheet_at, stack_sheets, with_blank_after,
};
pub use stroke::{
    Image, InkPoint, LinePattern, MathBox, Rgba, Stroke, StrokeId, StrokeStyle, TextBox, Tool,
};
