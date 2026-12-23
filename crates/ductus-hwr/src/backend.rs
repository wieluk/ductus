use crate::builtin::Model;
use crate::detect::PrintLine;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tiny_skia::Pixmap;

pub trait Recognizer: Send {
    fn recognize(&self, png: &[u8], lang: &str) -> Result<String, String>;
    /// The lines of print on a scanned page.
    fn find_print(&self, page: &Pixmap, lang: &str) -> Result<Vec<PrintLine>, String>;
    /// Reads one of them.
    fn read_print(&self, page: &Pixmap, line: &PrintLine, lang: &str) -> Result<String, String>;
}

/// A built-in model (see [`crate::builtin`]), loaded on first use.
pub struct Builtin {
    dir: std::path::PathBuf,
    id: String,
}

/// Unused this long, a model is unloaded: the text models take about 300 MB, the formula one 600 MB.
const IDLE_UNLOAD: Duration = Duration::from_secs(5 * 60);

struct Loaded {
    model: Model,
    used: Instant,
}

type Slot = Arc<Mutex<Option<Loaded>>>;

/// One copy of each model, shared by background recognition and conversions.
static SLOTS: Mutex<Vec<(PathBuf, Slot)>> = Mutex::new(Vec::new());

fn slot(path: &Path) -> Slot {
    let mut slots = SLOTS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, slot)) = slots.iter().find(|(p, _)| p == path) {
        return Arc::clone(slot);
    }
    let slot = Slot::default();
    slots.push((path.to_owned(), Arc::clone(&slot)));
    slot
}

/// Unloads models unused for `idle`; a model in use stays.
fn unload_idle(idle: Duration) {
    let slots: Vec<Slot> = SLOTS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .map(|(_, slot)| Arc::clone(slot))
        .collect();
    let mut unloaded = false;
    for slot in slots {
        if let Ok(mut loaded) = slot.try_lock()
            && loaded.as_ref().is_some_and(|l| l.used.elapsed() >= idle)
        {
            *loaded = None;
            unloaded = true;
        }
    }
    if unloaded {
        ductus_core::release_freed_memory();
    }
}

fn start_unloading() {
    static STARTED: std::sync::Once = std::sync::Once::new();
    STARTED.call_once(|| {
        let _ = std::thread::Builder::new()
            .name("hwr-unload".into())
            .spawn(|| {
                loop {
                    std::thread::sleep(Duration::from_secs(30));
                    unload_idle(IDLE_UNLOAD);
                }
            });
    });
}

impl Recognizer for Builtin {
    /// "text" reads with the model of every language in `lang` and keeps the most confident reading.
    fn recognize(&self, png: &[u8], lang: &str) -> Result<String, String> {
        let image = Pixmap::decode_png(png).map_err(|e| e.to_string())?;
        self.best(lang, |model| model.recognize(&image, lang))
    }

    fn find_print(&self, page: &Pixmap, lang: &str) -> Result<Vec<PrintLine>, String> {
        let id = *crate::builtin::text_models(lang)
            .first()
            .ok_or("no model")?;
        let detector = Path::new(id).join(crate::builtin::DETECTOR);
        self.with(&detector, |model| match model {
            Model::Detector(d) => d.lines(page),
            _ => Err("not a detector".into()),
        })
    }

    fn read_print(&self, page: &Pixmap, line: &PrintLine, lang: &str) -> Result<String, String> {
        let image = line.cut(page).ok_or("empty line")?;
        self.best(lang, |model| match model.read_print(&image) {
            // A picture or a rule taken for text.
            Err(e) if e == crate::text::NO_INK => Ok(Default::default()),
            reading => reading,
        })
    }
}

impl Builtin {
    fn best(
        &self,
        lang: &str,
        mut read: impl FnMut(&mut Model) -> Result<(String, f64), String>,
    ) -> Result<String, String> {
        let ids = match self.id.as_str() {
            "text" => crate::builtin::text_models(lang),
            id => vec![id],
        };
        let mut best: Option<(String, f64)> = None;
        for id in ids {
            let reading = self.with(Path::new(id), &mut read)?;
            if best.as_ref().is_none_or(|b| reading.1 > b.1) {
                best = Some(reading);
            }
        }
        Ok(best.unwrap_or_default().0)
    }

    /// Uses a model, loading it first if necessary.
    fn with<T>(
        &self,
        model: &Path,
        run: impl FnOnce(&mut Model) -> Result<T, String>,
    ) -> Result<T, String> {
        let path = self.dir.join(model);
        let slot = slot(&path);
        let mut loaded = slot.lock().map_err(|_| "recognizer failed before")?;
        let loaded = match &mut *loaded {
            Some(loaded) => loaded,
            empty => {
                start_unloading();
                empty.insert(Loaded {
                    model: Model::load(&path)?,
                    used: Instant::now(),
                })
            }
        };
        let result = run(&mut loaded.model);
        loaded.used = Instant::now();
        result
    }
}

pub struct Fixed(pub String);

impl Recognizer for Fixed {
    fn recognize(&self, _png: &[u8], _lang: &str) -> Result<String, String> {
        Ok(self.0.clone())
    }

    /// All of the page's ink as one line.
    fn find_print(&self, page: &Pixmap, _lang: &str) -> Result<Vec<PrintLine>, String> {
        let ink = crate::image::ink_bounds(page, 160);
        Ok(ink
            .into_iter()
            .map(|(x, y, w, h)| PrintLine {
                x: x as f32,
                y: y as f32,
                width: w as f32,
                height: h as f32,
                slope: 0.0,
            })
            .collect())
    }

    fn read_print(&self, _page: &Pixmap, _line: &PrintLine, _lang: &str) -> Result<String, String> {
        Ok(self.0.clone())
    }
}

/// `kind` is "builtin" (models in `dir`, `model` names one or is "text") or "fixed:<text>" (tests).
pub fn from_settings(kind: &str, dir: &str, model: &str) -> Option<Box<dyn Recognizer>> {
    match kind {
        "builtin" => Some(Box::new(Builtin {
            dir: dir.into(),
            id: model.into(),
        })),
        k => k
            .strip_prefix("fixed:")
            .map(|text| Box::new(Fixed(text.into())) as Box<dyn Recognizer>),
    }
}
