//! Pages are written on their own thread: writing a big page stalled the interface.
//! Writes run in the order they were queued; whatever reads or moves files waits for them.

use crate::worker::{guarded, lock, thread};
use std::collections::HashMap;
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;

type Write = Box<dyn FnOnce() -> Result<(), ductus_format::Error> + Send>;

/// A write that ended.
pub struct Done {
    pub page: String,
    /// "" when it was saved.
    pub error: String,
    /// It held the user's changes, not only what can be made again, like read handwriting.
    pub edited: bool,
}

#[derive(Default)]
struct State {
    /// Writes queued and not done yet, by page.
    pending: HashMap<String, usize>,
    /// Since last asked.
    done: Vec<Done>,
}

struct Job {
    page: String,
    edited: bool,
    write: Write,
}

pub struct Saver {
    jobs: Option<Sender<Job>>,
    state: Arc<(Mutex<State>, Condvar)>,
    thread: Option<JoinHandle<()>>,
}

impl Saver {
    pub fn new() -> Self {
        let (jobs, inbox) = channel::<Job>();
        let state = Arc::<(Mutex<State>, Condvar)>::default();
        let shared = Arc::clone(&state);
        let thread = thread("saving", move || {
            while let Ok(job) = inbox.recv() {
                // A write that panics must not leave anyone waiting for it.
                let outcome = guarded(|| (job.write)().map_err(|e| e.to_string()));
                finish(&shared, job.page, job.edited, outcome);
            }
        });
        Self {
            jobs: Some(jobs),
            state,
            thread: Some(thread),
        }
    }

    pub fn queue(
        &self,
        page: &str,
        edited: bool,
        write: impl FnOnce() -> Result<(), ductus_format::Error> + Send + 'static,
    ) {
        *lock(&self.state.0)
            .pending
            .entry(page.to_owned())
            .or_default() += 1;
        let job = Job {
            page: page.to_owned(),
            edited,
            write: Box::new(write),
        };
        if self
            .jobs
            .as_ref()
            .is_none_or(|jobs| jobs.send(job).is_err())
        {
            let stopped = Err("Saving has stopped.".to_owned());
            finish(&self.state, page.to_owned(), edited, stopped);
        }
    }

    fn wait_while(&self, waiting: impl Fn(&State) -> bool) {
        let state = lock(&self.state.0);
        drop(self.state.1.wait_while(state, |s| waiting(s)));
    }

    /// Until every queued write is done.
    pub fn wait(&self) {
        self.wait_while(|s| !s.pending.is_empty());
    }

    /// Until `page`'s queued writes are done; others may still run.
    pub fn wait_for(&self, page: &str) {
        self.wait_while(|s| s.pending.contains_key(page));
    }

    pub fn busy(&self) -> bool {
        !lock(&self.state.0).pending.is_empty()
    }

    pub fn take_done(&self) -> Vec<Done> {
        std::mem::take(&mut lock(&self.state.0).done)
    }
}

fn finish(
    (state, changed): &(Mutex<State>, Condvar),
    page: String,
    edited: bool,
    outcome: Result<(), String>,
) {
    let mut s = lock(state);
    if let Some(n) = s.pending.get_mut(&page) {
        *n -= 1;
        if *n == 0 {
            s.pending.remove(&page);
        }
    }
    s.done.push(Done {
        page,
        error: outcome.err().unwrap_or_default(),
        edited,
    });
    changed.notify_all();
}

impl Drop for Saver {
    /// Quitting finishes the writes first.
    fn drop(&mut self) {
        drop(self.jobs.take());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
