//! Reading selected ink, to replace it with text or a formula.

use crate::ffi::qobject::{ConvertState, LineJob};
use crate::recognize::{Config, Loaded};
use crate::worker::{Worker, guarded};

#[derive(Default)]
struct Converted {
    result: String,
    /// Ids of the strokes that were read.
    strokes: String,
    /// The loaded model stays for the next conversion.
    recognizer: Loaded,
}

#[derive(Default)]
pub struct ConvertHandle(Worker<Converted>);

pub fn open_converter() -> Box<ConvertHandle> {
    Box::default()
}

impl ConvertHandle {
    /// Reads `jobs` with the recognizer from `ductus_hwr::from_settings`; results joined by line breaks.
    /// Lines read as nothing (a drawing, say) are left out, and so are their strokes.
    pub fn start(&self, kind: &str, dir: &str, model: &str, lang: &str, jobs: Vec<LineJob>) {
        let config: Config = (kind.to_owned(), dir.to_owned(), model.to_owned());
        let lang = lang.to_owned();
        let prepare = |c: &mut Converted| {
            c.result.clear();
            c.strokes.clear();
        };
        self.0.start("convert", prepare, move |worker| {
            let mut recognizer = std::mem::take(&mut worker.status().state.recognizer);
            let (mut lines, mut strokes) = (Vec::new(), Vec::new());
            let outcome = match recognizer.for_config(&config) {
                None => Err("no recognizer".to_owned()),
                Some(r) => jobs.into_iter().try_for_each(|job| {
                    let text = guarded(|| r.recognize(&job.png, &lang))?;
                    if !text.trim().is_empty() {
                        lines.push(text);
                        strokes.push(job.key);
                    }
                    Ok(())
                }),
            };
            worker.status().state = Converted {
                result: lines.join("\n"),
                strokes: strokes.join(" "),
                recognizer,
            };
            outcome
        });
    }

    pub fn state(&self) -> ConvertState {
        let s = self.0.status();
        ConvertState {
            busy: s.busy,
            result: s.state.result.clone(),
            strokes: s.state.strokes.clone(),
            error: s.error.clone(),
        }
    }
}
