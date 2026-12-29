//! Earlier versions of pages and PDFs, kept in the library's data folder, and putting them back.

use super::{Library, NodeKind, PAGE_EXTENSION, PDF_EXTENSION, pdf_key, split};
use crate::Error;
use crate::page::read_page;
use std::fs;
use std::path::PathBuf;
use std::time::SystemTime;

#[derive(Debug, Clone, PartialEq)]
pub struct Version {
    /// Milliseconds since the epoch: when this version was replaced.
    pub saved: u64,
    pub file: PathBuf,
}

impl Library {
    fn history_key(&self, rel: &str) -> Result<(String, NodeKind), Error> {
        let (_, kind) = self.entry_path(rel)?;
        match kind {
            NodeKind::Page => Ok((self.page_history(rel, &self.load_page(rel)?.id)?, kind)),
            NodeKind::Pdf => Ok((pdf_key(rel), kind)),
            _ => Err(Error::Invalid(
                "Only pages and PDFs keep earlier versions.".into(),
            )),
        }
    }

    /// Earlier versions of a page or PDF, newest first.
    pub fn versions(&self, rel: &str) -> Result<Vec<Version>, Error> {
        let (key, _) = self.history_key(rel)?;
        let mut versions: Vec<Version> = self
            .history(&key)?
            .into_iter()
            .filter_map(|file| {
                let saved = file.file_stem()?.to_str()?.parse().ok()?;
                Some(Version { saved, file })
            })
            .collect();
        versions.reverse();
        Ok(versions)
    }

    fn version(&self, rel: &str, saved: u64) -> Result<(String, NodeKind, PathBuf), Error> {
        let (key, kind) = self.history_key(rel)?;
        let file = self
            .versions(rel)?
            .into_iter()
            .find(|v| v.saved == saved)
            .ok_or_else(|| Error::Invalid("That version no longer exists.".into()))?
            .file;
        Ok((key, kind, file))
    }

    /// The current state becomes a version first, so a restore can be undone the same way.
    pub fn restore_version(&mut self, rel: &str, saved: u64) -> Result<(), Error> {
        let (_, _, file) = self.version(rel, saved)?;
        let bytes = fs::read(&file)?;
        let (current, _) = self.entry_path(rel)?;
        self.keep_version(rel)?;
        super::write_atomic(&current, &bytes)
    }

    /// Keeps the file as it is now as a version, whatever the usual interval.
    pub fn keep_version(&mut self, rel: &str) -> Result<(), Error> {
        let (key, kind) = self.history_key(rel)?;
        let (current, _) = self.entry_path(rel)?;
        let extension = if kind == NodeKind::Pdf {
            PDF_EXTENSION
        } else {
            PAGE_EXTENSION
        };
        self.snapshot_as(&key, &current, extension)?;
        self.snapshots.insert(key, SystemTime::now());
        Ok(())
    }

    /// `rel` gets the contents of `copy`, a sync tool's second version of it; what was there
    /// becomes a version.
    pub fn replace_with_conflict_copy(&mut self, rel: &str, copy: &str) -> Result<(), Error> {
        let (_, kind) = self.history_key(rel)?;
        let (_, copy_kind) = self.history_key(copy)?;
        if kind != copy_kind {
            return Err(Error::Invalid(
                "These two aren't the same kind of page.".into(),
            ));
        }
        let (current, _) = self.entry_path(rel)?;
        let mut bytes = fs::read(self.entry_path(copy)?.0)?;
        if kind == NodeKind::Page {
            let mut page = read_page(&String::from_utf8_lossy(&bytes))?;
            if let Some(pdf) = &page.pdf {
                let to = self.assets_dir(rel);
                if !to.join(pdf).is_file() {
                    fs::create_dir_all(&to)?;
                    fs::copy(self.assets_dir(copy).join(pdf), to.join(pdf))?;
                }
            }
            // It stays the page it is.
            let id = self.load_page(rel)?.id;
            if page.id != id {
                page.id = id;
                bytes = super::write_page(&page).into_bytes();
            }
        }
        self.keep_version(rel)?;
        super::write_atomic(&current, &bytes)
    }

    /// An earlier version as a new page or PDF next to the original; returns its path.
    pub fn copy_version(&self, rel: &str, saved: u64, name: &str) -> Result<String, Error> {
        let (_, kind, file) = self.version(rel, saved)?;
        let (parent, _) = split(rel);
        let name = self.unique_name(parent, &super::validate_name(name)?);
        let (new_rel, to) = self.target(parent, &name, kind);
        let bytes = fs::read(&file)?;
        if kind == NodeKind::Page {
            // A copy is a page of its own, with a new id and its own PDF.
            let mut page = read_page(&String::from_utf8_lossy(&bytes))?;
            page.id = crate::new_id();
            if let Some(pdf) = &page.pdf {
                let source = self.assets_dir(rel).join(pdf);
                if source.is_file() {
                    let assets = self.assets_dir(&new_rel);
                    fs::create_dir_all(&assets)?;
                    fs::copy(source, assets.join(pdf))?;
                }
            }
            let text = super::write_page(&page);
            super::write_atomic(&to, text.as_bytes())?;
        } else {
            super::write_atomic(&to, &bytes)?;
            self.start_pdf_history(&new_rel);
        }
        self.put_in_order(parent, &name, None)?;
        Ok(new_rel)
    }
}
