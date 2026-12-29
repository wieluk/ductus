//! Pages are plain SVG: the ink is ordinary paths; the raw pen samples live in the Ductus namespace.

use base64::engine::general_purpose::STANDARD as BASE64;
use ductus_core::{Document, Png};
use std::collections::BTreeMap;

mod markdown;
mod numbers;
mod path;
mod read;
mod write;
pub use markdown::safe_markdown;
pub use read::read_page;
pub use write::write_page;

pub const SVG_NS: &str = "http://www.w3.org/2000/svg";
pub const DX_NS: &str = "https://ductus.app/ns/1";
pub const FORMAT_VERSION: u32 = 1;
/// How a picture's data URL starts, so other programs show it without extra files.
const PNG_DATA: &str = "data:image/png;base64,";

#[derive(Debug, Clone)]
pub struct PageFile {
    pub id: String,
    pub document: Document,
    pub pdf: Option<String>,
    /// A cache: it can always be recognized again from the ink.
    pub recognized: Vec<RecognizedLine>,
    /// PNG bytes by the name the document's images use; written into the page itself.
    pub pictures: BTreeMap<String, Png>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RecognizedLine {
    /// Changes with the ink, so edited lines are recognized again.
    pub key: String,
    pub text: String,
    pub rect: (f64, f64, f64, f64),
    pub lang: Option<String>,
    /// A fingerprint of each stroke it was read from. Empty in files of earlier versions.
    pub ink: Vec<u64>,
}

/// A name for a file in a page's folder, not a path into other folders.
pub(crate) fn is_plain_file_name(name: &str) -> bool {
    !name.is_empty()
        && name != "."
        && name != ".."
        && !name.contains(['/', '\\', ':'])
        && !name.chars().any(char::is_control)
}

#[cfg(test)]
mod tests;
