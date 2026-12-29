//! SQLite's WAL lets the worker write while searches read.

use crate::ffi::qobject::{SearchHit, TagRow};
use crate::library::LibraryHandle;
use crate::scans::{ScanConfig, ScanReader};
use crate::worker::{LastInput, lock, lower_priority, thread};
use ductus_format::Library;
use ductus_format::library::{pdf_stem, split};
use ductus_search::{Hit, Index, Progress, Scope};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};

enum Job {
    Scan,
    File(String),
    /// Read scanned pages this way from now on.
    Reader(ScanConfig),
}

#[derive(Default)]
struct Status {
    /// Jobs sent and not yet done, so a search can wait for a page just saved.
    pending: usize,
    progress: Progress,
    error: String,
    /// Scanned pages still to be read.
    scans_left: usize,
    scan_error: String,
}

pub struct SearchHandle {
    reader: Index,
    jobs: Sender<Job>,
    status: Arc<Mutex<Status>>,
    cancel: Arc<AtomicBool>,
    input: Arc<LastInput>,
    scan_config: RefCell<ScanConfig>,
}

type Result<T> = std::result::Result<T, ductus_search::Error>;

pub fn open_search(cache_dir: &str, root: &str, data_dir: &str) -> Result<Box<SearchHandle>> {
    let db = ductus_search::index_path(Path::new(cache_dir), Path::new(root));
    // Opening here first creates the tables before the worker starts.
    let reader = Index::open(&db)?;
    let (jobs, inbox) = channel();
    let status = Arc::<Mutex<Status>>::default();
    let cancel = Arc::<AtomicBool>::default();
    let input = LastInput::new();
    let worker = Indexer {
        inbox,
        status: Arc::clone(&status),
        cancel: Arc::clone(&cancel),
        input: Arc::clone(&input),
    };
    let (root, data_dir) = (PathBuf::from(root), PathBuf::from(data_dir));
    thread("search-index", move || {
        lower_priority();
        let index = Index::open(&db).map_err(|e| e.to_string());
        let library = Library::open(&root, &data_dir).map_err(|e| e.to_string());
        match index.and_then(|index| Ok((index, library?))) {
            Ok((index, library)) => worker.run(index, &library),
            Err(error) => {
                // Nothing sent from now on is waited for.
                drop(worker.inbox);
                let mut s = lock(&worker.status);
                s.error = error;
                s.pending = 0;
            }
        }
    });
    Ok(Box::new(SearchHandle {
        reader,
        jobs,
        status,
        cancel,
        input,
        scan_config: RefCell::default(),
    }))
}

/// Keeps the index up to date on its own thread.
struct Indexer {
    inbox: Receiver<Job>,
    status: Arc<Mutex<Status>>,
    cancel: Arc<AtomicBool>,
    input: Arc<LastInput>,
}

impl Indexer {
    fn run(&self, mut index: Index, library: &Library) {
        let mut reader: Option<ScanReader> = None;
        // Scanned pages may be waiting; they are read while there is nothing else to do.
        let mut waiting = false;
        loop {
            let job = match &mut reader {
                Some(reader) if waiting => match self.inbox.recv_timeout(self.input.quiet_for()) {
                    Ok(job) => job,
                    Err(RecvTimeoutError::Disconnected) => return,
                    Err(RecvTimeoutError::Timeout) => {
                        if self.cancel.load(Ordering::Relaxed) {
                            return;
                        }
                        if self.input.quiet_for().is_zero() {
                            waiting = self.read_scan(reader, &mut index);
                        }
                        continue;
                    }
                },
                _ => match self.inbox.recv() {
                    Ok(job) => job,
                    Err(_) => return,
                },
            };
            if self.cancel.load(Ordering::Relaxed) {
                return;
            }
            let result = match job {
                Job::Scan => index.update(library, &self.cancel, |p| {
                    lock(&self.status).progress = p;
                }),
                Job::File(path) => index.index_file(library, &path, true),
                Job::Reader(config) => {
                    reader = ScanReader::new(config);
                    lock(&self.status).scan_error.clear();
                    Ok(())
                }
            };
            waiting = true;
            let models = reader.as_ref().map(ScanReader::models);
            let left = models.map_or(0, |models| index.scans_left(&models).unwrap_or(0));
            let mut s = lock(&self.status);
            s.scans_left = left;
            s.pending = s.pending.saturating_sub(1);
            s.error = result.err().map(|e| e.to_string()).unwrap_or_default();
        }
    }

    /// A bit more of the scanned pages; false when there is nothing left to read.
    fn read_scan(&self, reader: &mut ScanReader, index: &mut Index) -> bool {
        let step = reader.step(index);
        let more = *step.as_ref().unwrap_or(&!reader.gave_up());
        let left = if more {
            index.scans_left(&reader.models()).unwrap_or(0)
        } else {
            0
        };
        let mut s = lock(&self.status);
        s.scans_left = left;
        if let Err(e) = step {
            s.scan_error = e;
        }
        more
    }
}

impl Drop for SearchHandle {
    fn drop(&mut self) {
        // The worker stops after its current file; the channel closing ends it.
        self.cancel.store(true, Ordering::Relaxed);
    }
}

impl SearchHandle {
    fn send(&self, job: Job) {
        lock(&self.status).pending += 1;
        if self.jobs.send(job).is_err() {
            lock(&self.status).pending = 0;
        }
    }

    pub fn refresh(&self) {
        self.send(Job::Scan);
    }

    pub fn reindex(&self, path: &str) {
        self.send(Job::File(path.to_owned()));
    }

    /// `kind` as for the recognizer ("off" for none), with its models in `dir`.
    pub fn read_scans(&self, kind: &str, dir: &str, langs: &str) {
        let config = ScanConfig {
            kind: kind.to_owned(),
            dir: dir.to_owned(),
            langs: langs.to_owned(),
            threads: ductus_hwr::threads(),
        };
        if *self.scan_config.borrow() != config {
            self.scan_config.replace(config.clone());
            self.send(Job::Reader(config));
        }
    }

    pub fn user_active(&self) {
        self.input.now();
    }

    pub fn scans_left(&self) -> usize {
        lock(&self.status).scans_left
    }

    pub fn scan_error(&self) -> String {
        lock(&self.status).scan_error.clone()
    }

    pub fn indexing(&self) -> bool {
        lock(&self.status).pending > 0
    }

    pub fn index_progress(&self) -> Vec<u64> {
        let progress = lock(&self.status).progress;
        vec![progress.done as u64, progress.total as u64]
    }

    pub fn index_error(&self) -> String {
        lock(&self.status).error.clone()
    }

    pub fn search(&self, query: &str, scope: &str, page: &str, limit: usize) -> Vec<SearchHit> {
        let scope = match scope {
            "names" => Scope::Names,
            "todos" => Scope::Todos,
            "page" => Scope::Page(page),
            _ => Scope::All,
        };
        let mut hits = self.hits(query, scope, limit);
        // The words suggestions are made for are English.
        let languages = &self.scan_config.borrow().langs;
        if languages.split(',').any(|l| l == "en") {
            let similar = self.reader.similar(query, scope, limit - hits.len());
            hits.extend(
                similar
                    .unwrap_or_default()
                    .into_iter()
                    .map(|hit| SearchHit {
                        similar: true,
                        ..row(hit)
                    }),
            );
        }
        hits
    }

    pub fn pages_named(&self, query: &str, limit: usize) -> Vec<SearchHit> {
        self.hits(query, Scope::Names, limit)
    }

    pub fn tags(&self, start: &str, page: &str) -> Vec<TagRow> {
        let page = (!page.is_empty()).then_some(page);
        let tags = self.reader.tags_like(start, page).unwrap_or_default();
        tags.into_iter()
            .map(|(name, pages)| TagRow { name, pages })
            .collect()
    }

    pub fn linked_pages(&self, library: &LibraryHandle, path: &str) -> Vec<String> {
        self.reader
            .linked_pages(library.lib(), path)
            .unwrap_or_default()
    }

    fn hits(&self, query: &str, scope: Scope, limit: usize) -> Vec<SearchHit> {
        let hits = self.reader.search(query, scope, limit).unwrap_or_default();
        hits.into_iter().map(row).collect()
    }
}

fn row(h: Hit) -> SearchHit {
    let (folder, name) = split(&h.path);
    let title = pdf_stem(name).unwrap_or(name);
    let (x, y, w, height) = h.rect.unwrap_or((0.0, 0.0, -1.0, -1.0));
    SearchHit {
        title: title.to_owned(),
        location: folder.replace('/', " › "),
        path: h.path,
        kind: h.kind.name().to_owned(),
        page: h.page.map_or(-1, |p| p as i64),
        x,
        y,
        w,
        h: height,
        snippet: h.snippet,
        similar: false,
    }
}
