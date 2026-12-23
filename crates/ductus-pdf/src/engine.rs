use crate::Error;
use pdfium_render::prelude::Pdfium;
use std::sync::OnceLock;

static ENGINE: OnceLock<Result<Pdfium, String>> = OnceLock::new();

fn load() -> Result<Pdfium, String> {
    let mut errors = Vec::new();
    for path in ductus_core::library_paths("pdfium", "DUCTUS_PDFIUM") {
        match Pdfium::bind_to_library(&path) {
            Ok(bindings) => return Ok(Pdfium::new(bindings)),
            Err(e) => errors.push(format!("{}: {e}", path.display())),
        }
    }
    Err(format!("pdfium not found ({})", errors.join("; ")))
}

pub fn engine() -> Result<&'static Pdfium, Error> {
    ENGINE
        .get_or_init(load)
        .as_ref()
        .map_err(|e| Error::Unavailable(e.clone()))
}

pub fn pdfium_status() -> Option<String> {
    engine().err().map(|e| e.to_string())
}
