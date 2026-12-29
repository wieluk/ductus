//! Sound recorded with a page or PDF, in the folder beside it.

use super::{Error, Library, fs, move_path};
use std::path::{Path, PathBuf};

const PREFIX: &str = "recording-";
const EXTENSION: &str = ".ogg";

/// The recording a file holds, by its name.
fn recording_id(file_name: &str) -> Option<u64> {
    let digits = file_name.strip_prefix(PREFIX)?.strip_suffix(EXTENSION)?;
    let id = digits.parse().ok()?;
    (digits.bytes().all(|b| b.is_ascii_digit()) && !digits.starts_with('0')).then_some(id)
}

impl Library {
    /// The recordings of a page, oldest first. An id is when it was started: the digits of its
    /// date and time.
    pub fn recordings(&self, rel: &str) -> Vec<u64> {
        let files = fs::read_dir(self.assets_dir(rel)).into_iter().flatten();
        let ids = files.flatten().filter_map(|entry| {
            let is_file = entry.file_type().is_ok_and(|t| t.is_file());
            recording_id(&entry.file_name().to_string_lossy()).filter(|_| is_file)
        });
        let mut ids: Vec<u64> = ids.collect();
        ids.sort_unstable();
        ids
    }

    pub fn recording_file(&self, rel: &str, id: u64) -> PathBuf {
        let name = format!("{PREFIX}{id}{EXTENSION}");
        self.assets_dir(rel).join(name)
    }

    /// Moves a finished recording to its page.
    pub fn add_recording(&self, rel: &str, id: u64, file: &Path) -> Result<(), Error> {
        self.entry_path(rel)?;
        fs::create_dir_all(self.assets_dir(rel))?;
        move_path(file, &self.recording_file(rel, id))
    }

    /// For good.
    pub fn remove_recording(&self, rel: &str, id: u64) -> Result<(), Error> {
        fs::remove_file(self.recording_file(rel, id))?;
        // Only a folder that is empty now goes.
        let _ = fs::remove_dir(self.assets_dir(rel));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ductus_core::PageSettings;

    const ID: u64 = 20_261_229_094_500;

    #[test]
    fn recordings_stay_with_their_page() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("Notes");
        let mut lib = Library::open(&root, &dir.path().join("data")).unwrap();
        lib.create_folder("", "Physics").unwrap();
        let page = lib
            .create_page("", "Week 1", PageSettings::default())
            .unwrap();
        // Of the same name, with recordings of their own.
        let pdf = lib.add_pdf("Physics", "Week 1", b"%PDF-1.4").unwrap();
        for (entry, sound, id) in [(&page, "page", ID), (&pdf, "pdf", ID + 1)] {
            let file = dir.path().join("new.ogg");
            std::fs::write(&file, sound).unwrap();
            lib.add_recording(entry, id, &file).unwrap();
            assert!(!file.exists());
        }
        std::fs::write(lib.assets_dir(&page).join("recording-1x.ogg"), "").unwrap();
        for (entry, sound, id) in [(page, "page", ID), (pdf, "pdf", ID + 1)] {
            let sound_of = |rel: &str| {
                assert_eq!(lib.recordings(rel), [id], "{rel}");
                std::fs::read_to_string(lib.recording_file(rel, id)).unwrap()
            };
            assert_eq!(sound_of(&entry), sound);
            let renamed = lib.rename(&entry, "Week 2").unwrap();
            assert!(lib.recordings(&entry).is_empty());
            let moved = lib.move_to(&renamed, "Physics", None);
            let moved = moved.unwrap_or(renamed);
            assert_eq!(sound_of(&moved), sound);
            let trashed = lib.delete(&moved).unwrap();
            assert!(lib.recordings(&moved).is_empty());
            let back = lib.restore(&trashed).unwrap();
            assert_eq!(sound_of(&back), sound);
            lib.remove_recording(&back, id).unwrap();
            assert!(lib.recordings(&back).is_empty());
            lib.delete(&back).unwrap();
        }
        assert!(lib.add_recording("gone", ID, &root).is_err());
    }
}
