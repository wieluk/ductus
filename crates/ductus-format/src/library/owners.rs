//! Which page each history belongs to. A page's history goes by its id, which a file manager's
//! copy of the page has as well: the copy then gets a history of its own.

use super::{ASSETS_SUFFIX, Library, plain_file, split};
use crate::Error;
use crate::browse::moved;
use std::collections::BTreeMap;
use std::fs;

/// Pages by the history they have.
const OWNERS_FILE: &str = "histories.json";

type Owners = BTreeMap<String, String>;

impl Library {
    /// Another window or an earlier run may have written it, so it is read each time.
    fn owners(&self) -> Owners {
        super::read_data(&self.data.join(OWNERS_FILE))
    }

    fn save_owners(&self, owners: &Owners) -> Result<(), Error> {
        super::write_data(&self.data.join(OWNERS_FILE), owners)
    }

    /// Whether that page is still there, or in the trash, from where it may come back.
    fn has_page(&self, page: &str, id: &str) -> bool {
        if self.page_file(page).is_file() {
            return self.load_page(page).is_ok_and(|p| p.id == id);
        }
        self.was_deleted(page)
    }

    /// The name of the history of the page `rel` with this id.
    pub(super) fn page_history(&self, rel: &str, id: &str) -> Result<String, Error> {
        let mut owners = self.owners();
        if owners.get(id).is_some_and(|owner| owner == rel) {
            return Ok(id.to_owned());
        }
        let copies = format!("{id}-copy-");
        let own = |(key, owner): &(&String, &String)| *owner == rel && key.starts_with(&copies);
        if let Some((key, _)) = owners.iter().find(own) {
            return Ok(key.clone());
        }
        // Renamed outside of Ductus, the page with this id is simply this one now.
        let taken = owners.get(id).is_some_and(|owner| self.has_page(owner, id));
        let key = match taken {
            true => copies + &crate::new_id(),
            false => id.to_owned(),
        };
        owners.insert(key.clone(), rel.to_owned());
        self.save_owners(&owners)?;
        Ok(key)
    }

    /// Histories follow their pages when `from` becomes `to`.
    pub(crate) fn owners_moved(&self, from: &str, to: &str) -> Result<(), Error> {
        let mut owners = self.owners();
        let mut changed = false;
        for owner in owners.values_mut() {
            if let Some(new) = moved(owner, from, to) {
                *owner = new;
                changed = true;
            }
        }
        if changed {
            self.save_owners(&owners)?;
        }
        Ok(())
    }

    /// The PDF a page is written over. A file manager's copy of the page alone lacks it: then it
    /// is fetched from the page it was copied from.
    pub fn read_page_pdf(&self, rel: &str, file: &str) -> Result<Vec<u8>, Error> {
        let own = self.assets_dir(rel).join(plain_file(file)?);
        match fs::read(&own) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            read => return Ok(read?),
        }
        let id = self.load_page(rel)?.id;
        let recorded = self.owners().remove(&id);
        let (folder, _) = split(rel);
        let beside = self.child_names(folder)?.into_iter();
        let beside = beside.map(|name| Self::join(folder, &name));
        let original = recorded.into_iter().chain(beside).find(|page| {
            page != rel
                && self.assets_dir(page).join(file).is_file()
                && self.load_page(page).is_ok_and(|p| p.id == id)
        });
        let Some(original) = original else {
            let (_, name) = split(rel);
            return Err(Error::Invalid(format!(
                "The PDF below this page is missing: {file} belongs in the folder \
                 \u{201c}{name}{ASSETS_SUFFIX}\u{201d} beside it."
            )));
        };
        let bytes = fs::read(self.assets_dir(&original).join(file))?;
        fs::create_dir_all(self.assets_dir(rel))?;
        super::write_atomic(&own, &bytes)?;
        Ok(bytes)
    }
}
