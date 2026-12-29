//! Handwriting recognition: ink lines found from geometry, read by built-in ONNX models. Printed
//! lines on scanned pages are found by a model, too.

pub mod backend;
pub mod builtin;
mod detect;
mod formula;
mod image;
pub mod lines;
mod runtime;
mod text;

pub use backend::{Recognizer, from_settings};
pub use detect::PrintLine;
pub use lines::{InkLine, find_lines, ink_png, key_of, line_png, stroke_key};
pub use runtime::{set_processor_share, threads};
