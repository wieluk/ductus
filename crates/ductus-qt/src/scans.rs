//! Reads scanned PDF pages for search, a line at a time so the search worker can do other work
//! in between.

use crate::worker::guarded;
use ductus_hwr::{PrintLine, Recognizer};
use ductus_pdf::PdfFile;
use ductus_search::{Index, ScanLine, ScanPage};
use std::path::PathBuf;
use std::time::SystemTime;
use tiny_skia::Pixmap;

/// Pixels per document unit: 200 dpi, which small print needs.
const SCALE: f64 = 200.0 / 96.0;
/// Posters are drawn coarser than that.
const LONGEST: f64 = 4000.0;

#[derive(Clone, Default, PartialEq)]
pub struct ScanConfig {
    /// As for `ductus_hwr::from_settings`; nothing is read when that is "off".
    pub kind: String,
    pub dir: String,
    pub langs: String,
    /// Read with again when the processor's share changes.
    pub threads: usize,
}

impl ScanConfig {
    /// What pages are read with: they are read again when this changes.
    pub fn models(&self) -> String {
        if self.kind == "builtin" {
            ductus_hwr::builtin::text_models(&self.langs).join(",")
        } else {
            self.kind.clone()
        }
    }
}

struct OpenFile {
    path: PathBuf,
    written: Option<SystemTime>,
    pdf: PdfFile,
    keys: Vec<(usize, u64)>,
}

/// The page being read.
struct Task {
    key: u64,
    scale: f64,
    picture: Pixmap,
    /// The next one last.
    left: Vec<PrintLine>,
    read: Vec<ScanLine>,
}

pub struct ScanReader {
    config: ScanConfig,
    recognizer: Box<dyn Recognizer>,
    file: Option<OpenFile>,
    /// The key of the page being worked on.
    reading: Option<u64>,
    task: Option<Task>,
    /// Pages that can't be read, until the settings change.
    failed: Vec<u64>,
}

impl ScanReader {
    pub fn new(config: ScanConfig) -> Option<Self> {
        let recognizer = ductus_hwr::from_settings(&config.kind, &config.dir, "text")?;
        Some(Self {
            config,
            recognizer,
            file: None,
            reading: None,
            task: None,
            failed: Vec::new(),
        })
    }

    pub fn models(&self) -> String {
        self.config.models()
    }

    /// Broken models fail on every page.
    pub fn gave_up(&self) -> bool {
        self.failed.len() >= 3
    }

    /// Does the next bit of work; false when every page is read. A page that fails is left out.
    pub fn step(&mut self, index: &mut Index) -> Result<bool, String> {
        if self.gave_up() {
            return Ok(false);
        }
        let done = self.advance(index);
        if done.is_err()
            && let Some(key) = self.reading.take()
        {
            self.task = None;
            self.failed.push(key);
        }
        done
    }

    fn advance(&mut self, index: &mut Index) -> Result<bool, String> {
        let models = self.models();
        if let Some(task) = &mut self.task {
            if let Some(line) = task.left.pop() {
                let (recognizer, langs) = (&self.recognizer, &self.config.langs);
                let text = guarded(|| recognizer.read_print(&task.picture, &line, langs))?;
                let (x, y, w, h) = line.bounds();
                let at = |v: f32| f64::from(v) / task.scale;
                task.read.push(ScanLine {
                    text,
                    rect: (at(x), at(y), at(w), at(h)),
                });
            } else {
                let (key, read) = (task.key, std::mem::take(&mut task.read));
                self.task = None;
                index
                    .finish_scan(key, &models, &read)
                    .map_err(|e| e.to_string())?;
            }
            return Ok(true);
        }
        let Some(page) = index
            .next_scan(&models, &self.failed)
            .map_err(|e| e.to_string())?
        else {
            // Nothing more to read: the file and its memory can go.
            self.file = None;
            return Ok(false);
        };
        self.reading = Some(page.key);
        let Some((picture, scale)) = self.draw(&page) else {
            // Gone or changed meanwhile; indexing it again finds its pages.
            index.forget_scan(&page).map_err(|e| e.to_string())?;
            return Ok(true);
        };
        let (recognizer, langs) = (&self.recognizer, &self.config.langs);
        let mut left = guarded(|| recognizer.find_print(&picture, langs))?;
        left.reverse();
        self.task = Some(Task {
            key: page.key,
            scale,
            picture,
            left,
            read: Vec::new(),
        });
        Ok(true)
    }

    fn draw(&mut self, page: &ScanPage) -> Option<(Pixmap, f64)> {
        let meta = std::fs::metadata(&page.file).ok()?;
        if ductus_format::library::online_only(&meta) {
            return None;
        }
        let written = meta.modified().ok();
        let open = self.file.as_ref();
        if !open.is_some_and(|f| f.path == page.file && f.written == written) {
            self.file = None;
            let bytes = std::fs::read(&page.file).ok()?;
            let keys = ductus_pdf::scanned_pages(&bytes).ok()?;
            // What was written on the page isn't print.
            let (_, bytes) = ductus_pdf::read_saved(bytes).ok()?;
            self.file = Some(OpenFile {
                path: page.file.clone(),
                written,
                pdf: PdfFile::open(bytes).ok()?,
                keys,
            });
        }
        let file = self.file.as_ref()?;
        if !file.keys.contains(&(page.page, page.key)) {
            return None;
        }
        let &(w, h) = file.pdf.page_sizes().get(page.page)?;
        let scale = SCALE.min(LONGEST / w.max(h));
        let mut picture = Pixmap::new((w * scale).ceil() as u32, (h * scale).ceil() as u32)?;
        picture.fill(tiny_skia::Color::WHITE);
        file.pdf
            .render_into(page.page, &mut picture, (0.0, 0.0), scale)
            .ok()?;
        Some((picture, scale))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ductus_format::Library;
    use ductus_search::Scope;

    /// The scan fixture in a library, read with this.
    fn read(config: ScanConfig) -> (Index, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let mut library = Library::open(dir.path().join("Notes"), &dir.path().join("app")).unwrap();
        library.create_folder("", "Books").unwrap();
        let scan = include_bytes!("../../../tests/fixtures/scan.pdf");
        library.save_pdf("Books/scan.pdf", scan).unwrap();
        let mut index = Index::open(&dir.path().join("index.sqlite")).unwrap();
        index
            .update(&library, &std::sync::atomic::AtomicBool::new(false), |_| {})
            .unwrap();
        let mut reader = ScanReader::new(config).unwrap();
        while reader.step(&mut index).unwrap() {}
        (index, dir)
    }

    #[test]
    fn a_scan_is_read_and_found() {
        if ductus_pdf::engine().is_err() {
            return;
        }
        let (index, _dir) = read(ScanConfig {
            kind: "fixed:Photosynthesis".into(),
            ..ScanConfig::default()
        });
        let hits = index.search("synthesis", Scope::All, 10).unwrap();
        assert_eq!(hits.len(), 1);
        let (x, y, w, h) = hits[0].rect.unwrap();
        assert!(x >= 0.0 && y >= 0.0 && w > 100.0 && w < 800.0 && h > 100.0 && h < 1200.0);
    }

    #[test]
    fn broken_models_stop_reading() {
        let dir = tempfile::tempdir().unwrap();
        let mut reader = ScanReader::new(ScanConfig {
            kind: "builtin".into(),
            dir: dir.path().to_string_lossy().into_owned(),
            ..ScanConfig::default()
        })
        .unwrap();
        reader.failed = vec![1, 2, 3];
        let mut index = Index::open(&dir.path().join("index.sqlite")).unwrap();
        assert!(reader.gave_up());
        assert_eq!(reader.step(&mut index), Ok(false));
    }

    /// With the downloaded models: `DUCTUS_MODELS_DIR=… cargo test -- --ignored real_models`.
    #[test]
    #[ignore = "needs the downloaded models"]
    fn real_models_read_a_scan() {
        let (index, _dir) = read(ScanConfig {
            kind: "builtin".into(),
            dir: std::env::var("DUCTUS_MODELS_DIR").unwrap(),
            langs: "en".into(),
            threads: 0,
        });
        for (word, top) in [("Photosynthesis", 0.0), ("exercise 7b", 200.0)] {
            let hits = index.search(word, Scope::All, 10).unwrap();
            assert_eq!(hits.len(), 1, "{word}");
            let (x, y, w, h) = hits[0].rect.unwrap();
            println!("{word}: {x:.0} {y:.0} {w:.0} {h:.0}: {}", hits[0].snippet);
            assert!(y > top && h < 60.0);
        }
    }
}
