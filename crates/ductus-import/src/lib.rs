//! Notes from other apps, turned into ordinary Ductus pages: the originals are only read.

mod folder;
mod onenote;
mod rnote;
mod sheets;
mod xournal;

use ductus_core::{Document, InkPoint, Png, Rgba, Stroke, StrokeId, StrokeStyle};
use ductus_format::{Error, Library, escape_markdown};
use kurbo::{Affine, Rect};
use std::path::Path;

/// File extensions that can be imported, lower case.
const EXTENSIONS: &[&str] = &["xopp", "xoj", "rnote", "one", "onetoc2", "onepkg"];

pub struct ImportedPage {
    pub name: String,
    pub document: Document,
    /// The PDF the page is written over.
    pub pdf: Option<Vec<u8>>,
    /// PNG pictures by the names the document's images use; saved inside the page.
    pub pictures: Vec<(String, Png)>,
}

pub enum Entry {
    Page(Box<ImportedPage>),
    Folder {
        name: String,
        notebook: bool,
        color: Option<Rgba>,
        entries: Vec<Entry>,
    },
    /// Kept as it is, such as a PDF attached to a OneNote page.
    File {
        name: String,
        bytes: Vec<u8>,
    },
}

pub struct Import {
    pub entry: Entry,
    /// What couldn't be brought over, for the user.
    pub warnings: Vec<String>,
}

impl Import {
    fn page(page: ImportedPage, warnings: Vec<String>) -> Self {
        Self {
            entry: Entry::Page(Box::new(page)),
            warnings,
        }
    }
}

pub struct Saved {
    /// The page or folder created at the top.
    pub root: String,
    pub first_page: Option<String>,
}

pub fn supports(path: &Path) -> bool {
    extension(path).is_some_and(|e| EXTENSIONS.contains(&e.as_str()))
}

/// From the name rather than `Path::extension`: OneNote names notebooks just ".onetoc2".
fn extension(path: &Path) -> Option<String> {
    let name = path.file_name()?.to_str()?;
    Some(name.rsplit_once('.')?.1.to_ascii_lowercase())
}

/// A file, or a folder that becomes a notebook.
pub fn read(path: &Path) -> Result<Import, Error> {
    if path.is_dir() {
        return folder::read(path);
    }
    match extension(path).as_deref() {
        Some("xopp" | "xoj") => xournal::read(path),
        Some("rnote") => rnote::read(path),
        Some("one" | "onetoc2" | "onepkg") => onenote::read(path),
        _ => Err(Error::Invalid(format!(
            "{} isn't a file Ductus can import.",
            path.display()
        ))),
    }
}

pub fn save(library: &mut Library, parent: &str, import: &Import) -> Result<Saved, Error> {
    let mut first_page = None;
    let root = save_entry(library, parent, &import.entry, &mut first_page)?;
    Ok(Saved { root, first_page })
}

fn save_entry(
    library: &mut Library,
    parent: &str,
    entry: &Entry,
    first_page: &mut Option<String>,
) -> Result<String, Error> {
    match entry {
        Entry::Page(page) => {
            let name = library.unique_name(parent, &file_name(&page.name));
            let rel = library.add_page(
                parent,
                &name,
                page.document.clone(),
                page.pdf.as_deref(),
                page.pictures.iter().cloned(),
            )?;
            first_page.get_or_insert_with(|| rel.clone());
            Ok(rel)
        }
        Entry::Folder {
            name,
            notebook,
            color,
            entries,
        } => {
            let name = library.unique_name(parent, &file_name(name));
            let rel = library.create_folder(parent, &name)?;
            if *notebook {
                library.set_notebook(&rel, Some(&name))?;
            }
            if color.is_some() {
                library.set_color(&rel, *color)?;
            }
            for entry in entries {
                save_entry(library, &rel, entry, first_page)?;
            }
            Ok(rel)
        }
        Entry::File { name, bytes } => {
            let name = file_name(name);
            match ductus_format::library::pdf_stem(&name) {
                Some(stem) => {
                    let stem = library.unique_name(parent, stem);
                    library.add_pdf(parent, &stem, bytes)
                }
                None => library.add_file(parent, &name, bytes),
            }
        }
    }
}

/// A title as a file name: characters file systems refuse become dashes.
fn file_name(title: &str) -> String {
    let refused = |c: char| r#"/\:*?"<>|"#.contains(c) || c.is_control();
    let name = title.replace(refused, "-");
    let name = name.trim().trim_matches('.').trim();
    if name.is_empty() {
        "Imported".into()
    } else {
        name.chars().take(120).collect()
    }
}

/// Unpacked data from one file; more than this is a broken or hostile one.
const MAX_UNPACKED: u64 = 512 << 20;

fn too_large() -> Error {
    Error::Invalid("The file unpacks to more than 512 MB.".into())
}

/// Reads at most `MAX_UNPACKED` bytes: a few bytes of gzip can unpack to gigabytes.
fn read_unpacked(reader: impl std::io::Read) -> Result<Vec<u8>, Error> {
    use std::io::Read as _;
    let mut out = Vec::new();
    reader.take(MAX_UNPACKED + 1).read_to_end(&mut out)?;
    if out.len() as u64 > MAX_UNPACKED {
        return Err(too_large());
    }
    Ok(out)
}

/// Unpacked if it's gzipped, else as it is.
fn gunzip(raw: Vec<u8>) -> Result<Vec<u8>, Error> {
    if raw.starts_with(&[0x1f, 0x8b]) {
        read_unpacked(flate2::read::MultiGzDecoder::new(&raw[..]))
    } else {
        Ok(raw)
    }
}

/// A file's name without extension, or `fallback`.
fn stem(path: &Path, fallback: &str) -> String {
    path.file_stem()
        .map_or_else(|| fallback.into(), |s| s.to_string_lossy().into_owned())
}

const PNG_START: &[u8] = b"\x89PNG\r\n\x1a\n";

/// A page's pictures as PNG, named by content like pictures pasted in.
#[derive(Default)]
struct Pictures(Vec<(String, Png)>);

impl Pictures {
    /// The name the document uses for it.
    fn add(&mut self, bytes: &[u8]) -> Option<String> {
        let png = if bytes.starts_with(PNG_START) {
            bytes.into()
        } else {
            Png::from(encode_png(&image::load_from_memory(bytes).ok()?)?)
        };
        let name = ductus_core::picture_name(&png);
        if !self.0.iter().any(|(n, _)| *n == name) {
            self.0.push((name.clone(), png));
        }
        Some(name)
    }
}

fn encode_png(image: &image::DynamicImage) -> Option<Vec<u8>> {
    let mut out = std::io::Cursor::new(Vec::new());
    image.write_to(&mut out, image::ImageFormat::Png).ok()?;
    Some(out.into_inner())
}

fn pixel_size(bytes: &[u8]) -> Option<(f64, f64)> {
    let (w, h) = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()?
        .into_dimensions()
        .ok()?;
    Some((f64::from(w.max(1)), f64::from(h.max(1))))
}

/// Roughly how large text is when its box isn't stored, in the unit of its font size.
fn text_size(text: &str, size: f64) -> (f64, f64) {
    let longest = text.lines().map(|l| l.chars().count()).max().unwrap_or(0);
    let lines = text.lines().count().max(1);
    (
        longest.max(4) as f64 * size * 0.6,
        lines as f64 * size * 1.35,
    )
}

/// A stroke through (x, y, pressure).
fn stroke(style: StrokeStyle, points: impl IntoIterator<Item = (f64, f64, f64)>) -> Stroke {
    let points = points.into_iter().map(|(x, y, pressure)| InkPoint {
        pressure: pressure as f32,
        ..InkPoint::at(x, y)
    });
    Stroke {
        id: StrokeId(0),
        style,
        points: resample(points),
    }
}

/// Points every two units, like Ductus's own: sparse ones (shapes, rulers) would lose their
/// corners to smoothing, and dense ones (other apps sample far more) make pages slow.
fn resample(points: impl Iterator<Item = InkPoint>) -> Vec<InkPoint> {
    const STEP: f64 = 2.0;
    const MIN_STEP: f64 = 0.4;
    const MAX_PER_SEGMENT: f64 = 4096.0;
    let sane = |v: f64| v.is_finite() && v.abs() <= ductus_core::MAX_COORD;
    let mut points = points
        .filter(|p| sane(p.x) && sane(p.y) && p.pressure.is_finite())
        .peekable();
    let mut kept: Vec<InkPoint> = Vec::new();
    while let Some(p) = points.next() {
        match kept.last_mut() {
            // Like the pen: a press harder in place still counts.
            Some(last)
                if points.peek().is_some() && (p.x - last.x).hypot(p.y - last.y) < MIN_STEP =>
            {
                last.pressure = last.pressure.max(p.pressure);
            }
            _ => kept.push(p),
        }
    }
    let mut out = Vec::with_capacity(kept.len());
    for (a, b) in kept.iter().zip(kept.iter().skip(1)) {
        if out.len() >= ductus_core::MAX_POINTS {
            break;
        }
        out.push(*a);
        let steps = ((b.x - a.x).hypot(b.y - a.y) / STEP).ceil();
        let steps = steps.min(MAX_PER_SEGMENT) as usize;
        out.extend((1..steps).map(|i| {
            let t = i as f64 / steps as f64;
            InkPoint {
                x: a.x + (b.x - a.x) * t,
                y: a.y + (b.y - a.y) * t,
                pressure: a.pressure + (b.pressure - a.pressure) * t as f32,
                ..*a
            }
        }));
    }
    out.extend(kept.last());
    out
}

/// Clockwise; a mirrored one can't be shown as such and counts as straight.
fn degrees(t: Affine) -> f64 {
    let [a, b, ..] = t.as_coeffs();
    match t.determinant() > 0.0 {
        true => b.atan2(a).to_degrees(),
        false => 0.0,
    }
}

/// A box a matrix places, before its turn, and the turn in degrees.
fn placed(t: Affine, natural: Rect) -> (Rect, f64) {
    let [a, b, c, d, ..] = t.as_coeffs();
    let size = (natural.width() * a.hypot(b), natural.height() * c.hypot(d));
    let rect = Rect::from_center_size(t * natural.center(), size);
    (rect, degrees(t))
}

/// Escapes a line start that would begin a list, a numbered list or a heading underline.
fn guard_line_start(line: &mut String) {
    let start = line.trim_start();
    let digits = start.chars().take_while(char::is_ascii_digit).count();
    let numbered = digits > 0 && matches!(start[digits..].chars().next(), Some('.' | ')'));
    if start.starts_with(['-', '+', '=']) || numbered {
        let at = line.len() - start.len() + if numbered { digits } else { 0 };
        line.insert(at, '\\');
    }
}

/// Plain text as Markdown that shows it unchanged.
fn plain_markdown(text: &str) -> String {
    let paragraph = |text: &str| {
        let lines = text.lines().map(|line| {
            let mut line = escape_markdown(line.trim_end());
            guard_line_start(&mut line);
            line
        });
        lines.collect::<Vec<_>>().join("\\\n")
    };
    let text = text.replace("\r\n", "\n");
    let mut paragraphs: Vec<String> = text.split("\n\n").map(paragraph).collect();
    paragraphs.retain(|p| !p.is_empty());
    paragraphs.join("\n\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_text_stays_plain() {
        assert_eq!(plain_markdown("a*b\n- c\n2. d"), "a\\*b\\\n\\- c\\\n2\\. d");
        assert_eq!(plain_markdown("one\n\ntwo"), "one\n\ntwo");
    }

    #[test]
    fn long_gaps_get_points() {
        let point = |x: f64| InkPoint::at(x, 0.0);
        let dense = resample([0.0, 1.0, 9.0].map(point).into_iter());
        let xs: Vec<f64> = dense.iter().map(|p| p.x).collect();
        assert_eq!(xs, [0.0, 1.0, 3.0, 5.0, 7.0, 9.0]);
        // Dense samples thin out to the pen's spacing; the stroke still ends where it did.
        let thin = resample((0..=10).map(|i| point(f64::from(i) * 0.1)));
        let xs: Vec<f64> = thin.iter().map(|p| p.x).collect();
        assert_eq!(xs, [0.0, 0.4, 0.8, 1.0]);
    }

    #[test]
    fn titles_become_file_names() {
        assert_eq!(file_name("Lecture 3: Limits?"), "Lecture 3- Limits-");
        assert_eq!(file_name(" .. "), "Imported");
    }
}
