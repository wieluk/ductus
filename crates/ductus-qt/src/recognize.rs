//! Reads the page's handwriting line by line while the user does nothing else.

use crate::ffi::qobject::RecognitionResult;
use crate::worker::{LastInput, guarded, lock, lower_priority, thread};
use ductus_core::Stroke;
use ductus_hwr::{InkLine, Recognizer};
use std::collections::HashSet;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};

/// A line's own strokes: its image is drawn on the worker, not on the interface thread.
struct Job {
    page: String,
    line: InkLine,
    ink: Vec<Stroke>,
    lang: String,
}

/// Kind, folder and model, as for `ductus_hwr::from_settings`.
pub type Config = (String, String, String);

/// A recognizer, kept while the settings stay: a built-in model takes seconds to load.
#[derive(Default)]
pub struct Loaded {
    /// The settings and thread count the recognizer was made for.
    made_for: Option<(Config, usize)>,
    recognizer: Option<Box<dyn Recognizer>>,
}

impl Loaded {
    pub fn for_config(&mut self, config: &Config) -> Option<&dyn Recognizer> {
        let wanted = Some((config.clone(), ductus_hwr::threads()));
        if self.made_for != wanted {
            self.recognizer = None; // two models may not fit in memory
            self.recognizer = ductus_hwr::from_settings(&config.0, &config.1, &config.2);
            self.made_for = wanted;
        }
        self.recognizer.as_deref()
    }
}

#[derive(Default)]
struct Shared {
    config: Config,
    queued: HashSet<(String, String)>,
    results: Vec<RecognitionResult>,
    error: String,
}

pub struct RecognitionHandle {
    jobs: Sender<Job>,
    shared: Arc<Mutex<Shared>>,
    input: Arc<LastInput>,
}

pub fn open_recognizer() -> Box<RecognitionHandle> {
    let (jobs, inbox) = channel();
    let shared = Arc::<Mutex<Shared>>::default();
    let input = LastInput::new();
    let (worker, last_input) = (Arc::clone(&shared), Arc::clone(&input));
    thread("handwriting", move || {
        lower_priority();
        read_lines(&inbox, &worker, &last_input);
    });
    Box::new(RecognitionHandle {
        jobs,
        shared,
        input,
    })
}

fn read_lines(inbox: &Receiver<Job>, shared: &Mutex<Shared>, input: &LastInput) {
    let mut recognizer = Loaded::default();
    while let Ok(job) = inbox.recv() {
        // Lines wait while the user scrolls or writes, so the page keeps up.
        loop {
            let wait = input.quiet_for();
            if wait.is_zero() {
                break;
            }
            std::thread::sleep(wait);
        }
        let config = lock(shared).config.clone();
        // One unreadable line must not end reading for the rest of the session.
        let outcome = guarded(|| {
            let png = ductus_hwr::line_png(&job.ink, &job.line, 96);
            match (recognizer.for_config(&config), png) {
                (Some(r), Some(png)) => r.recognize(&png, &job.lang),
                _ => Err(String::new()), // turned off meanwhile, or no ink to see
            }
        });
        let mut s = lock(shared);
        s.queued.remove(&(job.page.clone(), job.line.key.clone()));
        s.error = outcome.as_ref().err().cloned().unwrap_or_default();
        if let Ok(text) = outcome {
            let rect = job.line.rect;
            s.results.push(RecognitionResult {
                page: job.page,
                key: job.line.key,
                text,
                x: rect.x0,
                y: rect.y0,
                w: rect.width(),
                h: rect.height(),
                lang: job.lang,
            });
        }
    }
}

impl RecognitionHandle {
    pub fn configure(&self, kind: &str, dir: &str, model: &str) {
        lock(&self.shared).config = (kind.into(), dir.into(), model.into());
    }

    /// Queues a line of `strokes` unless it is queued already; true when it was added.
    pub(crate) fn submit(
        &self,
        page: &str,
        line: &InkLine,
        strokes: &[Stroke],
        lang: &str,
    ) -> bool {
        let entry = (page.to_owned(), line.key.clone());
        if !lock(&self.shared).queued.insert(entry) {
            return false;
        }
        let ink: Vec<Stroke> = line.strokes.iter().map(|&i| strokes[i].clone()).collect();
        let job = Job {
            page: page.into(),
            line: InkLine {
                strokes: (0..ink.len()).collect(),
                rect: line.rect,
                key: line.key.clone(),
            },
            ink,
            lang: lang.into(),
        };
        self.jobs.send(job).is_ok()
    }

    pub fn user_active(&self) {
        self.input.now();
    }

    pub fn pending(&self) -> usize {
        lock(&self.shared).queued.len()
    }

    pub fn take_results(&self) -> Vec<RecognitionResult> {
        std::mem::take(&mut lock(&self.shared).results)
    }

    pub fn last_error(&self) -> String {
        lock(&self.shared).error.clone()
    }
}
