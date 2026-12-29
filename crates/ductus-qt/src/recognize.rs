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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::convert::open_converter;
    use crate::ffi::qobject::LineJob;
    use ductus_core::{InkPoint, LinePattern, StrokeId, StrokeStyle};
    use std::time::{Duration, Instant};

    /// `text` in plain strokes, `wide` times as wide as usual; only a few letters are known.
    fn written(text: &str, wide: f64) -> Vec<Stroke> {
        let arch = |x: f64| {
            vec![
                (x, 1.0),
                (x, 0.5),
                (x + 0.2, 0.42),
                (x + 0.4, 0.55),
                (x + 0.4, 1.0),
            ]
        };
        let mut strokes: Vec<Vec<(f64, f64)>> = Vec::new();
        let mut x = 0.0;
        for c in text.chars() {
            let (parts, width): (Vec<Vec<(f64, f64)>>, f64) = match c {
                'l' => (vec![vec![(0.0, 0.0), (0.0, 1.0)]], 0.0),
                'i' => (
                    vec![
                        vec![(0.0, 0.45), (0.0, 1.0)],
                        vec![(0.0, 0.2), (0.01, 0.22)],
                    ],
                    0.0,
                ),
                't' => (
                    vec![
                        vec![(0.15, 0.1), (0.15, 1.0)],
                        vec![(0.0, 0.42), (0.32, 0.42)],
                    ],
                    0.32,
                ),
                'h' => (vec![vec![(0.0, 0.0), (0.0, 1.0)], arch(0.0)], 0.4),
                'n' => (vec![arch(0.0)], 0.4),
                'm' => (vec![arch(0.0), arch(0.4)], 0.8),
                'e' => (
                    vec![vec![
                        (0.0, 0.7),
                        (0.42, 0.7),
                        (0.36, 0.5),
                        (0.2, 0.44),
                        (0.05, 0.53),
                        (0.0, 0.72),
                        (0.06, 0.92),
                        (0.22, 1.0),
                        (0.4, 0.93),
                    ]],
                    0.42,
                ),
                'o' => {
                    let round = (0..=16).map(|i| {
                        let turn = f64::from(i) * std::f64::consts::TAU / 16.0;
                        (0.22 - 0.22 * turn.sin(), 0.72 - 0.28 * turn.cos())
                    });
                    (vec![round.collect()], 0.44)
                }
                _ => (Vec::new(), 0.15),
            };
            strokes.extend(
                parts
                    .into_iter()
                    .map(|p| p.iter().map(|q| (q.0 + x, q.1)).collect()),
            );
            x += width + 0.2;
        }
        strokes
            .into_iter()
            .enumerate()
            .map(|(i, points)| Stroke {
                id: StrokeId(i as u64),
                style: StrokeStyle::default(),
                points: points
                    .into_iter()
                    .map(|(x, y)| InkPoint::at(x * 48.0 * wide, y * 48.0))
                    .collect(),
            })
            .collect()
    }

    /// Ink from `tests/fixtures/ink`.
    fn fixture(json: &str) -> Vec<Stroke> {
        let strokes: Vec<serde_json::Value> = serde_json::from_str(json).unwrap();
        let strokes = strokes.iter().enumerate();
        strokes
            .map(|(i, s)| Stroke {
                id: StrokeId(i as u64),
                style: StrokeStyle {
                    width: s["width"].as_f64().unwrap(),
                    ..StrokeStyle::default()
                },
                points: s["points"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|p| InkPoint::at(p[0].as_f64().unwrap(), p[1].as_f64().unwrap()))
                    .collect(),
            })
            .collect()
    }

    /// Fails instead of waiting for ever.
    fn wait_while(busy: impl Fn() -> bool) {
        let give_up = Instant::now() + Duration::from_secs(120);
        while busy() {
            assert!(Instant::now() < give_up, "reading hangs");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// What the page's lines are read as for search.
    fn searched(ink: &[Stroke], dir: &str) -> Vec<String> {
        let recognizer = open_recognizer();
        recognizer.configure("builtin", dir, "text");
        for line in ductus_hwr::find_lines(ink) {
            assert!(recognizer.submit("page", &line, ink, "en"));
        }
        wait_while(|| recognizer.pending() > 0);
        assert_eq!(recognizer.last_error(), "");
        let results = recognizer.take_results().into_iter();
        results.map(|r| r.text).collect()
    }

    /// What "convert" makes of these images.
    fn converted(pngs: Vec<Vec<u8>>, dir: &str, model: &str) -> String {
        let job = |png| LineJob {
            png,
            key: String::new(),
            x: 0.0,
            y: 0.0,
            w: 0.0,
            h: 0.0,
        };
        let converter = open_converter();
        let jobs = pngs.into_iter().map(job).collect();
        converter.start("builtin", dir, model, "en", jobs);
        wait_while(|| converter.state().busy);
        assert_eq!(converter.state().error, "");
        converter.state().result
    }

    fn line_images(ink: &[Stroke]) -> Vec<Vec<u8>> {
        let lines = ductus_hwr::find_lines(ink);
        let png = |line| ductus_hwr::line_png(ink, line, 96).unwrap();
        lines.iter().map(png).collect()
    }

    /// With the downloaded models: `DUCTUS_MODELS_DIR=… cargo test -- --ignored real_models`.
    #[test]
    #[ignore = "needs the downloaded models"]
    fn real_models_read_narrow_writing_in_full() {
        let dir = std::env::var("DUCTUS_MODELS_DIR").unwrap();
        let text = "the moment on the hotel hill in the moonlit mile";
        for wide in [1.0, 0.5] {
            let ink = written(text, wide);
            let read = searched(&ink, &dir);
            assert_eq!(read.len(), 1);
            let read = &read[0];
            println!("{wide}: {read}");
            assert_eq!(converted(line_images(&ink), &dir, "text"), *read);
            // One misread word is fine, a lost one is not.
            let words: Vec<_> = read.split(' ').collect();
            assert_eq!(words.len(), text.split(' ').count(), "{read}");
            let right = text.split(' ').zip(&words).filter(|(a, b)| a == *b);
            assert!(right.count() >= 9, "{read}");
            assert_eq!(words.last(), text.split(' ').next_back().as_ref());
        }
    }

    /// As above.
    #[test]
    #[ignore = "needs the downloaded models"]
    fn real_models_read_words_above_each_other() {
        let dir = std::env::var("DUCTUS_MODELS_DIR").unwrap();
        let ink = fixture(include_str!(
            "../../../tests/fixtures/ink/stacked-words.json"
        ));
        assert_eq!(searched(&ink, &dir), ["lot", "lot"]);
        let read = converted(line_images(&ink), &dir, "text");
        assert_eq!(read.split_whitespace().collect::<Vec<_>>(), ["lot", "lot"]);
    }

    /// As above.
    #[test]
    #[ignore = "needs the downloaded models"]
    fn real_models_read_formulas_of_several_pens() {
        let dir = std::env::var("DUCTUS_MODELS_DIR").unwrap();
        let ink = fixture(include_str!("../../../tests/fixtures/ink/mixed-pens.json"));
        let all: Vec<usize> = (0..ink.len()).collect();
        let read = |ink: &[Stroke]| {
            let png = ductus_hwr::ink_png(ink, &all, 896).unwrap();
            let read = converted(vec![png], &dir, "math");
            println!("{read}");
            // The strokes of the letters are as straight as those of capitals.
            let read = read.replace(' ', "").to_lowercase();
            read.trim_matches(['\\', '[', ']', '$']).to_owned()
        };
        assert_eq!(read(&ink), "x+x+x+x=x");
        for pattern in [LinePattern::Dashed, LinePattern::Dotted] {
            let mut ink = ink.clone();
            ink.iter_mut().for_each(|s| s.style.pattern = pattern);
            assert_eq!(read(&ink), "x+x+x+x=x");
        }
    }
}
