//! Reading notes from other apps on a worker thread; the main thread then writes the pages.

use crate::ffi::qobject::ImportSummary;
use crate::worker::Worker;
use ductus_import::{Entry, Import};
use std::path::Path;

#[derive(Default)]
pub struct ImportHandle(Worker<Option<Import>>);

pub fn open_importer() -> Box<ImportHandle> {
    Box::default()
}

/// Xournal++, Rnote and OneNote files.
pub fn can_import(file: &str) -> bool {
    ductus_import::supports(Path::new(file))
}

impl ImportHandle {
    pub fn start(&self, file: &str) {
        let file = file.to_owned();
        self.0.start(
            "import",
            |import| *import = None,
            move |worker| {
                let import = ductus_import::read(Path::new(&file)).map_err(|e| e.to_string())?;
                worker.status().state = Some(import);
                Ok(())
            },
        );
    }

    pub fn busy(&self) -> bool {
        self.0.status().busy
    }

    pub(crate) fn take(&self) -> Result<Import, String> {
        let mut status = self.0.status();
        let import = status.state.take();
        let error = std::mem::take(&mut status.error);
        import.ok_or(if error.is_empty() {
            "Nothing was imported.".into()
        } else {
            error
        })
    }

    /// What was read, to show before anything is saved.
    pub fn summary(&self) -> ImportSummary {
        let status = self.0.status();
        let Some(import) = &status.state else {
            return ImportSummary {
                error: status.error.clone(),
                ..ImportSummary::default()
            };
        };
        let (kind, name) = match &import.entry {
            Entry::Page(page) => ("page", &page.name),
            Entry::Folder {
                notebook: true,
                name,
                ..
            } => ("notebook", name),
            Entry::Folder { name, .. } => ("section", name),
            Entry::File { name, .. } => ("file", name),
        };
        let (mut pages, mut folders) = (0, 0);
        count(&import.entry, &mut pages, &mut folders);
        ImportSummary {
            ready: true,
            kind: kind.into(),
            name: name.clone(),
            pages,
            // Without the one everything is in.
            sections: folders.saturating_sub(1),
            ..ImportSummary::default()
        }
    }

    /// Nothing is saved.
    pub fn discard(&self) {
        let _ = self.take();
    }
}

fn count(entry: &Entry, pages: &mut u32, folders: &mut u32) {
    match entry {
        Entry::Page(_) => *pages += 1,
        Entry::Folder { entries, .. } => {
            *folders += 1;
            for e in entries {
                count(e, pages, folders);
            }
        }
        Entry::File { .. } => {}
    }
}
