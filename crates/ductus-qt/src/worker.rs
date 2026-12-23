//! Work on threads of its own, so the interface never waits for it.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Also after a panic while it was locked.
pub fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

pub fn thread(name: &str, work: impl FnOnce() + Send + 'static) -> JoinHandle<()> {
    std::thread::Builder::new()
        .name(name.into())
        .spawn(work)
        .expect("a thread can be started")
}

/// A panic (a parser choking on a broken file, say) becomes an error message, so the worker still
/// finishes and the interface never waits for it forever.
pub fn guarded<T>(work: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)).unwrap_or_else(|panic| {
        let why = panic
            .downcast_ref::<&str>()
            .map(|s| (*s).to_owned())
            .or_else(|| panic.downcast_ref::<String>().cloned())
            .unwrap_or_default();
        Err(format!("an internal error stopped it ({why})"))
    })
}

/// Lowers the calling thread's priority; on Linux and Android threads it starts later inherit it.
pub fn lower_priority() {
    #[cfg(any(target_os = "linux", target_os = "android"))]
    #[allow(unsafe_code)]
    // SAFETY: setpriority only changes the scheduling of the calling thread.
    unsafe {
        libc::setpriority(libc::PRIO_PROCESS, libc::gettid() as libc::id_t, 10);
    }
}

/// When the user last scrolled, wrote or typed: background work waits a moment after that.
pub struct LastInput {
    started: Instant,
    /// Milliseconds after `started`.
    at: AtomicU64,
}

impl LastInput {
    const QUIET: Duration = Duration::from_millis(600);

    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            started: Instant::now(),
            at: AtomicU64::new(0),
        })
    }

    pub fn now(&self) {
        let now = u64::try_from(self.started.elapsed().as_millis()).unwrap_or(u64::MAX);
        self.at.store(now, Ordering::Relaxed);
    }

    /// How much longer to wait.
    pub fn quiet_for(&self) -> Duration {
        let at = Duration::from_millis(self.at.load(Ordering::Relaxed));
        Self::QUIET.saturating_sub(self.started.elapsed().saturating_sub(at))
    }
}

#[derive(Default)]
pub struct Status<S> {
    pub busy: bool,
    /// Of the last work, or "".
    pub error: String,
    pub state: S,
}

/// Does one thing at a time; the interface asks for its status.
#[derive(Default)]
pub struct Worker<S> {
    status: Arc<Mutex<Status<S>>>,
    cancel: Arc<AtomicBool>,
}

impl<S> Clone for Worker<S> {
    fn clone(&self) -> Self {
        Self {
            status: Arc::clone(&self.status),
            cancel: Arc::clone(&self.cancel),
        }
    }
}

impl<S: Send + 'static> Worker<S> {
    pub fn status(&self) -> MutexGuard<'_, Status<S>> {
        lock(&self.status)
    }

    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    pub fn cancelled(&self) -> &AtomicBool {
        &self.cancel
    }

    /// Runs `work` on a thread unless something still runs; `prepare` changes the state first.
    pub fn start(
        &self,
        name: &str,
        prepare: impl FnOnce(&mut S),
        work: impl FnOnce(&Self) -> Result<(), String> + Send + 'static,
    ) {
        let mut status = self.status();
        if status.busy {
            return;
        }
        status.busy = true;
        status.error.clear();
        prepare(&mut status.state);
        drop(status);
        self.cancel.store(false, Ordering::Relaxed);
        let worker = self.clone();
        thread(name, move || {
            let outcome = guarded(|| work(&worker));
            let mut status = worker.status();
            status.error = outcome.err().unwrap_or_default();
            status.busy = false;
        });
    }
}
