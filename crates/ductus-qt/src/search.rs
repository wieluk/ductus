//! SQLite's WAL lets the worker write while searches read.

use crate::ffi::qobject::{SearchHit, TagRow};
use crate::library::LibraryHandle;
use crate::scans::{ScanConfig, ScanReader};
use ductus_format::Library;
use ductus_search::{Index, Progress, Scope};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

enum Job {
    Scan,
    File(String),
    /// Read scanned pages this way from now on.
    Reader(ScanConfig),
}

/// How long after the last input scanned pages are left alone, so the page keeps up.
const QUIET: Duration = Duration::from_millis(600);

/// When the user last did something.
struct LastInput {
    started: Instant,
    /// Milliseconds after `started`.
    at: AtomicU64,
}

impl LastInput {
    fn now(&self) {
        let now = u64::try_from(self.started.elapsed().as_millis()).unwrap_or(u64::MAX);
        self.at.store(now, Ordering::Relaxed);
    }

    /// How much longer to wait.
    fn quiet_for(&self) -> Duration {
        let at = Duration::from_millis(self.at.load(Ordering::Relaxed));
        QUIET.saturating_sub(self.started.elapsed().saturating_sub(at))
    }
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
    let (jobs, inbox) = channel::<Job>();
    let status = Arc::new(Mutex::new(Status::default()));
    let cancel = Arc::new(AtomicBool::new(false));
    let worker_status = Arc::clone(&status);
    let worker_cancel = Arc::clone(&cancel);
    let input = Arc::new(LastInput {
        started: Instant::now(),
        at: AtomicU64::new(0),
    });
    let worker_input = Arc::clone(&input);
    let root = PathBuf::from(root);
    let data_dir = PathBuf::from(data_dir);
    std::thread::Builder::new()
        .name("search-index".into())
        .spawn(move || {
            crate::priority::lower_this_thread();
            let set = |f: &dyn Fn(&mut Status)| {
                if let Ok(mut s) = worker_status.lock() {
                    f(&mut s);
                }
            };
            let (mut index, library) = match (Index::open(&db), Library::open(&root, &data_dir)) {
                (Ok(index), Ok(library)) => (index, library),
                (index, library) => {
                    let error = index.err().map_or_else(
                        || library.err().map(|e| e.to_string()).unwrap_or_default(),
                        |e| e.to_string(),
                    );
                    // Nothing sent from now on is waited for.
                    drop(inbox);
                    return set(&|s| {
                        s.error = error.clone();
                        s.pending = 0;
                    });
                }
            };
            let mut reader: Option<ScanReader> = None;
            // Scanned pages may be waiting; they are read while there is nothing else to do.
            let mut waiting = false;
            loop {
                let job = if waiting && reader.is_some() {
                    match inbox.recv_timeout(worker_input.quiet_for()) {
                        Ok(job) => Some(job),
                        Err(RecvTimeoutError::Timeout) => None,
                        Err(RecvTimeoutError::Disconnected) => break,
                    }
                } else {
                    match inbox.recv() {
                        Ok(job) => Some(job),
                        Err(_) => break,
                    }
                };
                if worker_cancel.load(Ordering::Relaxed) {
                    break;
                }
                let Some(job) = job else {
                    if !worker_input.quiet_for().is_zero() {
                        continue;
                    }
                    if let Some(r) = &mut reader {
                        let step = r.step(&mut index);
                        waiting = step.as_ref().map_or(!r.gave_up(), |more| *more);
                        let left = index.scans_left(&r.models()).unwrap_or(0);
                        set(&|s| {
                            s.scans_left = if waiting { left } else { 0 };
                            if let Err(e) = &step {
                                s.scan_error.clone_from(e);
                            }
                        });
                    }
                    continue;
                };
                let result = match job {
                    Job::Scan => index.update(&library, &worker_cancel, |p| {
                        set(&|s| s.progress = p);
                    }),
                    Job::File(path) => index.index_file(&library, &path, true),
                    Job::Reader(config) => {
                        reader = ScanReader::new(config);
                        set(&|s| s.scan_error.clear());
                        Ok(())
                    }
                };
                waiting = true;
                let left = reader
                    .as_ref()
                    .map_or(0, |r| index.scans_left(&r.models()).unwrap_or(0));
                set(&|s| {
                    s.scans_left = left;
                    s.pending = s.pending.saturating_sub(1);
                    s.error = result
                        .as_ref()
                        .err()
                        .map(ToString::to_string)
                        .unwrap_or_default();
                });
            }
        })
        .map_err(ductus_search::Error::Io)?;
    Ok(Box::new(SearchHandle {
        reader,
        jobs,
        status,
        cancel,
        input,
        scan_config: RefCell::default(),
    }))
}

impl Drop for SearchHandle {
    fn drop(&mut self) {
        // The worker stops after its current file; the channel closing ends it.
        self.cancel.store(true, Ordering::Relaxed);
    }
}

impl SearchHandle {
    fn send(&self, job: Job) {
        if let Ok(mut s) = self.status.lock() {
            s.pending += 1;
        }
        if self.jobs.send(job).is_err()
            && let Ok(mut s) = self.status.lock()
        {
            s.pending -= 1;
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
        self.status.lock().map_or(0, |s| s.scans_left)
    }

    pub fn scan_error(&self) -> String {
        self.status
            .lock()
            .map(|s| s.scan_error.clone())
            .unwrap_or_default()
    }

    pub fn indexing(&self) -> bool {
        self.status.lock().is_ok_and(|s| s.pending > 0)
    }

    pub fn index_progress(&self) -> Vec<u64> {
        self.status
            .lock()
            .map(|s| vec![s.progress.done as u64, s.progress.total as u64])
            .unwrap_or_default()
    }

    pub fn index_error(&self) -> String {
        self.status
            .lock()
            .map(|s| s.error.clone())
            .unwrap_or_default()
    }

    pub fn search(&self, query: &str, scope: &str, page: &str, limit: usize) -> Vec<SearchHit> {
        let scope = match scope {
            "names" => Scope::Names,
            "page" => Scope::Page(page),
            _ => Scope::All,
        };
        self.hits(query, scope, limit)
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
        hits.into_iter()
            .map(|h| {
                let name = h.path.rsplit('/').next().unwrap_or(&h.path);
                let title = ductus_format::library::pdf_stem(name).unwrap_or(name);
                let (x, y, w, height) = h.rect.unwrap_or((0.0, 0.0, -1.0, -1.0));
                SearchHit {
                    title: title.to_owned(),
                    location: h
                        .path
                        .rsplit_once('/')
                        .map_or(String::new(), |(f, _)| f.replace('/', " › ")),
                    path: h.path,
                    kind: h.kind.name().to_owned(),
                    page: h.page.map_or(-1, |p| p as i64),
                    x,
                    y,
                    w,
                    h: height,
                    snippet: h.snippet,
                }
            })
            .collect()
    }
}
