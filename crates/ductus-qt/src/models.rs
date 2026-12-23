//! Downloading and removing the built-in recognition models.

use crate::ffi::qobject::{LanguageRow, ModelRow, ModelsState};
use crate::worker::Worker;
use std::path::PathBuf;
use std::sync::atomic::Ordering;

#[derive(Default)]
struct Download {
    model: String,
    received: u64,
    total: u64,
}

#[derive(Default)]
pub struct ModelsHandle(Worker<Download>);

pub fn open_models() -> Box<ModelsHandle> {
    Box::default()
}

pub fn model_rows(dir: &str) -> Vec<ModelRow> {
    ductus_hwr::builtin::MODELS
        .iter()
        .map(|m| ModelRow {
            id: m.id.into(),
            title: m.title.into(),
            size: m.size(),
            installed: ductus_hwr::builtin::installed(dir.as_ref(), m.id),
        })
        .collect()
}

pub fn languages() -> Vec<LanguageRow> {
    ductus_hwr::builtin::LANGUAGES
        .iter()
        .map(|l| LanguageRow {
            code: l.code.into(),
            english: l.english.into(),
            native: l.native.into(),
            model: l.model.into(),
        })
        .collect()
}

pub fn text_models(langs: &str) -> Vec<String> {
    ductus_hwr::builtin::text_models(langs)
        .into_iter()
        .map(String::from)
        .collect()
}

pub fn locale_language(locale: &str) -> String {
    ductus_hwr::builtin::locale_language(locale).into()
}

pub fn remove_model(dir: &str, id: &str) -> String {
    ductus_hwr::builtin::remove(dir.as_ref(), id)
        .err()
        .unwrap_or_default()
}

impl ModelsHandle {
    pub fn install(&self, dir: &str, id: &str) {
        let (dir, id) = (PathBuf::from(dir), id.to_owned());
        let download = Download {
            model: id.clone(),
            ..Download::default()
        };
        self.0.start(
            "models",
            |state| *state = download,
            move |worker| {
                let cancel = worker.cancelled();
                let outcome = ductus_hwr::builtin::install(&dir, &id, cancel, |done, total| {
                    let state = &mut worker.status().state;
                    (state.received, state.total) = (done, total);
                });
                // A cancel is no error to report.
                outcome.or_else(|e| cancel.load(Ordering::Relaxed).then_some(()).ok_or(e))
            },
        );
    }

    pub fn cancel(&self) {
        self.0.cancel();
    }

    pub fn state(&self) -> ModelsState {
        let s = self.0.status();
        ModelsState {
            busy: if s.busy {
                s.state.model.clone()
            } else {
                String::new()
            },
            received: s.state.received,
            total: s.state.total,
            error: s.error.clone(),
        }
    }
}
