use crate::ffi::qobject::UpdateState;
use crate::worker::Worker;
use ductus_update::Release;
use std::path::PathBuf;

#[derive(Default)]
struct Update {
    latest: Option<Release>,
    /// The notes of every release since the installed one, when there are several.
    notes: String,
    received: u64,
    total: u64,
    file: String,
}

#[derive(Default)]
pub struct UpdateHandle(Worker<Update>);

pub fn open_updater() -> Box<UpdateHandle> {
    #[cfg(feature = "test-hooks")]
    if std::env::var_os("DUCTUS_UPDATE_FEED").is_some() {
        ductus_update::allow_test_feeds();
    }
    Box::default()
}

/// Tests use their own key.
fn signing_key() -> String {
    #[cfg(feature = "test-hooks")]
    if let Ok(key) = std::env::var("DUCTUS_UPDATE_KEY") {
        return key;
    }
    ductus_update::PUBLIC_KEY.to_owned()
}

pub fn update_is_newer(latest: &str, current: &str) -> bool {
    ductus_update::is_newer(latest, current)
}

impl UpdateHandle {
    /// Test feeds are single releases; GitHub's list then adds the notes of skipped versions.
    pub fn check(&self, feed: &str, current: &str) {
        let (feed, list) = match feed {
            "" => (ductus_update::LATEST_RELEASE_URL.to_owned(), true),
            feed => (feed.to_owned(), false),
        };
        let current = current.to_owned();
        self.0.start(
            "update",
            |_| {},
            move |worker| {
                let outcome = ductus_update::latest_release(&feed);
                let notes = match (&outcome, list) {
                    (Ok(Some(_)), true) => ductus_update::releases(ductus_update::RELEASES_URL)
                        .map(|all| ductus_update::notes_since(&all, &current))
                        .unwrap_or_default(),
                    _ => String::new(),
                };
                let state = &mut worker.status().state;
                state.notes = notes;
                state.latest = outcome?;
                Ok(())
            },
        );
    }

    pub fn download(&self, suffix: &str, dir: &str) {
        let Some(release) = self.0.status().state.latest.clone() else {
            return;
        };
        let (suffix, dir) = (suffix.to_owned(), PathBuf::from(dir));
        self.0.start(
            "update",
            |_| {},
            move |worker| {
                let asset = release.asset_ending(&suffix).ok_or_else(|| {
                    format!("version {} has no {suffix} package", release.version)
                })?;
                let digest = ductus_update::signed_digest(&release, &asset.name, &signing_key())?;
                std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
                let dest = dir.join(&asset.name);
                let cancel = worker.cancelled();
                ductus_update::download(asset, &digest, &dest, cancel, |done, total| {
                    let state = &mut worker.status().state;
                    (state.received, state.total) = (done, total);
                })?;
                worker.status().state.file = dest.to_string_lossy().into_owned();
                Ok(())
            },
        );
    }

    pub fn cancel(&self) {
        self.0.cancel();
    }

    pub fn asset_url(&self, suffix: &str) -> String {
        let status = self.0.status();
        let latest = status.state.latest.as_ref();
        let asset = latest.and_then(|r| r.asset_ending(suffix));
        asset.map(|a| a.url.clone()).unwrap_or_default()
    }

    pub fn state(&self) -> UpdateState {
        let s = self.0.status();
        let (error, state) = (s.error.clone(), &s.state);
        let release = state.latest.clone().unwrap_or(Release {
            version: String::new(),
            notes: String::new(),
            page: ductus_update::RELEASES_PAGE.to_owned(),
            assets: Vec::new(),
        });
        UpdateState {
            busy: s.busy,
            latest: release.version,
            notes: if state.notes.is_empty() {
                release.notes
            } else {
                state.notes.clone()
            },
            page: release.page,
            error,
            received: state.received,
            total: state.total,
            file: state.file.clone(),
        }
    }
}
