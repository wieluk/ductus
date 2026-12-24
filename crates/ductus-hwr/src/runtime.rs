//! ONNX Runtime, loaded at runtime like pdfium: the app ships the library (build-aux/fetch-onnxruntime.sh).

use crate::builtin::err;
use ort::environment::Environment;
use ort::session::Session;
use std::path::Path;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, Ordering};

static ENVIRONMENT: OnceLock<Result<Environment, String>> = OnceLock::new();
/// The share of the processor models may use, in percent.
static PROCESSOR_SHARE: AtomicU32 = AtomicU32::new(50);

/// Models opened from now on use about `percent` of the processor's cores, at least one.
pub fn set_processor_share(percent: u32) {
    PROCESSOR_SHARE.store(percent.clamp(1, 100), Ordering::Relaxed);
}

/// The threads a model may run on.
pub fn threads() -> usize {
    let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
    (cores * PROCESSOR_SHARE.load(Ordering::Relaxed) as usize / 100).max(1)
}

fn load() -> Result<Environment, String> {
    let mut errors = Vec::new();
    for path in ductus_core::library_paths("onnxruntime", "DUCTUS_ONNXRUNTIME") {
        match ort::init_from(&path) {
            Ok(builder) => {
                // Microsoft's builds report to it by default; app.cpp turns off the rest.
                let builder = builder.with_name("ductus").with_telemetry(false);
                return builder.build().map_err(err);
            }
            Err(e) => errors.push(e.to_string()),
        }
    }
    Err(format!(
        "the recognizer runtime (ONNX Runtime) is missing: {}",
        errors.join("; ")
    ))
}

fn environment() -> Result<&'static Environment, String> {
    ENVIRONMENT.get_or_init(load).as_ref().map_err(Clone::clone)
}

pub(crate) fn session(path: &Path) -> Result<Session, String> {
    let builder = || {
        Session::builder(environment()?)
            .and_then(|b| Ok(b.with_intra_threads(threads())?.with_inter_threads(1)?))
            // Idle threads sleep: spinning keeps every core busy between lines.
            .and_then(|b| {
                Ok(b.with_intra_op_spinning(false)?
                    .with_inter_op_spinning(false)?)
            })
            .map_err(err)
    };
    builder()
        .and_then(|mut b| b.commit_from_file(path).map_err(err))
        .map_err(|e| format!("{}: {e}", path.display()))
}

/// Runs a model with one input and one output, given back with its shape.
pub(crate) fn run(
    session: &mut Session,
    shape: [usize; 4],
    data: Vec<f32>,
) -> Result<(Vec<usize>, Vec<f32>), String> {
    let input = ort::value::Tensor::from_array((shape, data)).map_err(err)?;
    let outputs = session.run(ort::inputs![input]).map_err(err)?;
    let output = outputs[0].try_extract_array::<f32>().map_err(err)?;
    Ok((output.shape().to_vec(), output.iter().copied().collect()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_processor_share_limits_threads_but_keeps_one() {
        let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
        set_processor_share(100);
        assert_eq!(threads(), cores);
        set_processor_share(25);
        assert_eq!(threads(), (cores / 4).max(1));
        set_processor_share(0);
        assert_eq!(threads(), (cores / 100).max(1));
        set_processor_share(50);
    }
}
