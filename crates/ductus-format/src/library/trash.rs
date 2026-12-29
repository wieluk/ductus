//! Deleted entries, kept in the library's data folder with where they came from.

use super::{ASSETS_SUFFIX, Library, NodeKind, move_all, now_ms, remove_path, split, stable_key};
use crate::Error;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

const TRASH_DIR: &str = "trash";
const TRASH_INDEX: &str = "trash.json";
const HISTORY_SUFFIX: &str = ".history";

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Deleted {
    /// Where it was, as a library path without extension (like the tree shows it).
    original: String,
    kind: NodeKind,
    /// Milliseconds since the epoch.
    deleted: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    assets: Option<String>,
    /// The folders with its PDFs' earlier versions, by where each PDF is inside.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    histories: BTreeMap<String, String>,
    /// Its place among the folder's entries, so it comes back there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    position: Option<usize>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TrashEntry {
    /// The entry's name inside the trash folder.
    pub id: String,
    pub original: String,
    pub kind: NodeKind,
    /// Milliseconds since the epoch.
    pub deleted: u64,
}

impl Library {
    fn trash_dir(&self) -> PathBuf {
        self.data.join(TRASH_DIR)
    }

    fn trash_index(&self) -> BTreeMap<String, Deleted> {
        super::read_data(&self.data.join(TRASH_INDEX))
    }

    fn save_trash_index(&self, index: &BTreeMap<String, Deleted>) -> Result<(), Error> {
        fs::create_dir_all(&self.data)?;
        super::write_data(&self.data.join(TRASH_INDEX), index)
    }

    /// Moves an entry (and what is in the folder beside it) into the trash; returns its trash id.
    pub fn delete(&self, rel: &str) -> Result<String, Error> {
        let (from, kind, parent, name) = self.entry(rel)?;
        let position = self.child_names(&parent)?.iter().position(|n| *n == name);
        let trash = self.trash_dir();
        fs::create_dir_all(&trash)?;
        let file_name = from
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let mut stamp = now_ms();
        while trash.join(format!("{stamp} {file_name}")).exists() {
            stamp += 1;
        }
        let id = format!("{stamp} {file_name}");
        let assets_dir = self.assets_dir(rel);
        let assets = (matches!(kind, NodeKind::Page | NodeKind::Pdf) && assets_dir.is_dir())
            .then(|| format!("{stamp} {name}{ASSETS_SUFFIX}"));
        let mut parts = vec![(from, trash.join(&id))];
        parts.extend(assets.iter().map(|a| (assets_dir.clone(), trash.join(a))));
        let mut histories = BTreeMap::new();
        for pdf in self.pdfs_at(rel, kind) {
            let versions = self.pdf_history(&format!("{rel}{pdf}"));
            if versions.is_dir() {
                let kept = stable_key(&format!("{id}{pdf}")) + HISTORY_SUFFIX;
                parts.push((versions, trash.join(&kept)));
                histories.insert(pdf, kept);
            }
        }
        // Listed first: a crash right after moving must not leave the entry nowhere to be seen.
        // The trash lists only what arrived, so an entry without its file stays hidden.
        let mut index = self.trash_index();
        index.insert(
            id.clone(),
            Deleted {
                original: Self::join(&parent, &name),
                kind,
                deleted: stamp,
                assets,
                histories,
                position,
            },
        );
        self.save_trash_index(&index)?;
        if let Err(e) = move_all(&parts) {
            index.remove(&id);
            let _ = self.save_trash_index(&index);
            return Err(e);
        }
        self.edit_order(&parent, |order| order.retain(|n| *n != name))?;
        self.path_lists_removed(rel)?;
        Ok(id)
    }

    /// Whether the page went into the trash, itself or with a folder.
    pub(super) fn was_deleted(&self, page: &str) -> bool {
        let trash = self.trash_dir();
        let inside = |d: &Deleted| crate::browse::moved(page, &d.original, "").is_some();
        let index = self.trash_index();
        index
            .iter()
            .any(|(id, d)| inside(d) && trash.join(id).exists())
    }

    /// Everything in the trash, most recently deleted first.
    pub fn trash(&self) -> Result<Vec<TrashEntry>, Error> {
        let dir = self.trash_dir();
        if !dir.is_dir() {
            return Ok(Vec::new());
        }
        let index = self.trash_index();
        let mut entries = Vec::new();
        for entry in fs::read_dir(&dir)?.flatten() {
            let id = entry.file_name().to_string_lossy().into_owned();
            if let Some(deleted) = index.get(&id) {
                entries.push(TrashEntry {
                    id,
                    original: deleted.original.clone(),
                    kind: deleted.kind,
                    deleted: deleted.deleted,
                });
            }
        }
        entries.sort_by(|a, b| b.deleted.cmp(&a.deleted).then_with(|| a.id.cmp(&b.id)));
        Ok(entries)
    }

    /// Puts an entry back where it was, numbered if the name is taken; returns its path.
    pub fn restore(&self, id: &str) -> Result<String, Error> {
        let mut index = self.trash_index();
        let from = self.trash_dir().join(id);
        let entry = index
            .remove(id)
            .filter(|_| from.exists())
            .ok_or_else(|| Error::Invalid("That item is no longer in the trash.".into()))?;
        let (parent, name) = split(&entry.original);
        fs::create_dir_all(self.abs(parent))?;
        let name = self.unique_name(parent, name);
        let (rel, to) = self.target(parent, &name, entry.kind);
        let mut parts = vec![(from, to)];
        if let Some(assets) = entry.assets.map(|a| self.trash_dir().join(a))
            && assets.is_dir()
        {
            parts.push((assets, self.assets_dir(&rel)));
        }
        for (pdf, kept) in entry.histories {
            let kept = self.trash_dir().join(kept);
            parts.extend(self.to_pdf_history(kept, &format!("{rel}{pdf}"))?);
        }
        move_all(&parts)?;
        self.save_trash_index(&index)?;
        self.put_in_order(parent, &name, entry.position)?;
        Ok(rel)
    }

    /// Deletes an entry from the trash for good.
    pub fn purge(&self, id: &str) -> Result<(), Error> {
        let mut index = self.trash_index();
        let Some(entry) = index.remove(id) else {
            return Err(Error::Invalid(format!(
                "\u{201c}{id}\u{201d} isn't in the trash."
            )));
        };
        let dir = self.trash_dir();
        let parts = [id.to_owned()].into_iter().chain(entry.assets);
        for part in parts.chain(entry.histories.into_values()) {
            let path = dir.join(part);
            if path.exists() {
                remove_path(&path)?;
            }
        }
        self.save_trash_index(&index)
    }

    /// Empties the trash.
    pub fn empty_trash(&self) -> Result<(), Error> {
        let dir = self.trash_dir();
        if dir.is_dir() {
            fs::remove_dir_all(&dir)?;
        }
        self.save_trash_index(&BTreeMap::new())
    }
}
