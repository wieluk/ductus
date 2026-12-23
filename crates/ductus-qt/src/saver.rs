//! Pages are written on their own thread: writing a big page stalled the interface.
//! Writes run in the order they were queued; whatever reads or moves files waits for them.

use std::collections::HashMap;
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::JoinHandle;

type Write = Box<dyn FnOnce() -> Result<(), ductus_format::Error> + Send>;

/// A write that ended.
#[derive(Debug, PartialEq)]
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

pub struct Saver {
    jobs: Option<Sender<(String, bool, Write)>>,
    state: Arc<(Mutex<State>, Condvar)>,
    thread: Option<JoinHandle<()>>,
}

impl Saver {
    pub fn new() -> Self {
        let (jobs, inbox) = channel::<(String, bool, Write)>();
        let state = Arc::new((Mutex::new(State::default()), Condvar::new()));
        let shared = Arc::clone(&state);
        let thread = std::thread::Builder::new()
            .name("saving".into())
            .spawn(move || {
                while let Ok((page, edited, write)) = inbox.recv() {
                    // A write that panics must not leave anyone waiting for it.
                    let error = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(write))
                    {
                        Ok(Ok(())) => String::new(),
                        Ok(Err(e)) => e.to_string(),
                        Err(_) => "Saving failed unexpectedly.".into(),
                    };
                    finish(
                        &shared,
                        Done {
                            page,
                            error,
                            edited,
                        },
                    );
                }
            })
            .expect("a thread can be started");
        Self {
            jobs: Some(jobs),
            state,
            thread: Some(thread),
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn queue(
        &self,
        page: &str,
        edited: bool,
        write: impl FnOnce() -> Result<(), ductus_format::Error> + Send + 'static,
    ) {
        *self.lock().pending.entry(page.to_owned()).or_default() += 1;
        let sent = self.jobs.as_ref().is_some_and(|jobs| {
            jobs.send((page.to_owned(), edited, Box::new(write)))
                .is_ok()
        });
        if !sent {
            let done = Done {
                page: page.to_owned(),
                error: "Saving has stopped.".into(),
                edited,
            };
            finish(&self.state, done);
        }
    }

    /// Until every queued write is done.
    pub fn wait(&self) {
        let mut state = self.lock();
        while !state.pending.is_empty() {
            state = self.state.1.wait(state).unwrap_or_else(|e| e.into_inner());
        }
    }

    /// Until `page`'s queued writes are done; others may still run.
    pub fn wait_for(&self, page: &str) {
        let mut state = self.lock();
        while state.pending.contains_key(page) {
            state = self.state.1.wait(state).unwrap_or_else(|e| e.into_inner());
        }
    }

    pub fn busy(&self) -> bool {
        !self.lock().pending.is_empty()
    }

    pub fn take_done(&self) -> Vec<Done> {
        std::mem::take(&mut self.lock().done)
    }
}

fn finish(state: &(Mutex<State>, Condvar), done: Done) {
    let mut s = state.0.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(n) = s.pending.get_mut(&done.page) {
        *n -= 1;
        if *n == 0 {
            s.pending.remove(&done.page);
        }
    }
    s.done.push(done);
    state.1.notify_all();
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
