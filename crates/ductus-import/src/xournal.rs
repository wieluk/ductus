//! Xournal++ (.xopp) and Xournal (.xoj): gzipped XML in points, one sheet per page.
//! Xournal++ 1.3 may instead zip that XML with its attachments.

use crate::sheets::{Sheet, assemble};
use crate::{Import, Pictures, pixel_size, plain_markdown, stroke, text_size};
use base64::Engine as _;
use ductus_core::{
    Image, Item, LinePattern, MathBox, PageBackground, PatternStyle, Rgba, Stroke, StrokeId,
    StrokeStyle, TextBox, Tool, UNITS_PER_POINT,
};
use ductus_format::Error;
use ductus_ink::pressure_for;
use kurbo::Affine;
use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};
use std::collections::HashMap;
use std::io::Cursor;
use std::path::{Path, PathBuf};

const K: f64 = UNITS_PER_POINT;

pub(crate) fn read(path: &Path) -> Result<Import, Error> {
    let raw = std::fs::read(path)?;
    let mut attachments = HashMap::new();
    let xml = if raw.starts_with(b"PK\x03\x04") {
        unpack(raw, &mut attachments)?
    } else {
        crate::gunzip(raw)?
    };
    let xml = String::from_utf8(xml).map_err(|_| Error::Invalid("The file isn't text.".into()))?;
    parse(&xml, path, attachments)
}

/// A packaged notebook's XML; its attachments are added by path.
fn unpack(raw: Vec<u8>, attachments: &mut HashMap<String, Vec<u8>>) -> Result<Vec<u8>, Error> {
    let bad = |e: zip::result::ZipError| Error::Invalid(format!("The package can't be read: {e}"));
    let mut zip = zip::ZipArchive::new(Cursor::new(raw)).map_err(bad)?;
    let mut xml = Vec::new();
    // The limit is for the whole package, not each file in it.
    let mut unpacked = 0;
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).map_err(bad)?;
        let name = entry.name().map_err(bad)?.into_owned();
        let attached = name.starts_with("attachments/") && entry.is_file();
        if name != "content.xml" && !attached {
            continue;
        }
        let bytes = crate::read_unpacked(&mut entry)?;
        unpacked += bytes.len() as u64;
        if unpacked > crate::MAX_UNPACKED {
            return Err(crate::too_large());
        }
        if attached {
            attachments.insert(name, bytes);
        } else {
            xml = bytes;
        }
    }
    Ok(xml)
}

/// An element's attributes.
struct Attrs(HashMap<String, String>);

impl Attrs {
    fn of(element: &BytesStart) -> Result<Self, Error> {
        let mut attrs = HashMap::new();
        for attr in element.attributes() {
            let attr = attr?;
            let value = attr.normalized_value(quick_xml::XmlVersion::Implicit1_0)?;
            attrs.insert(attr.key.into_inner().to_owned(), value.into_owned());
        }
        Ok(Self(attrs))
    }

    fn get(&self, key: &str) -> Option<&str> {
        self.0.get(key).map(String::as_str)
    }

    fn number(&self, key: &str) -> Option<f64> {
        self.get(key)?.trim().parse().ok()
    }

    fn numbers(&self, key: &str) -> Vec<f64> {
        self.get(key).map(numbers).unwrap_or_default()
    }

    /// Where a file it names lies.
    fn domain(&self) -> &str {
        self.get("domain").unwrap_or("absolute")
    }
}

struct Parser<'a> {
    file: &'a Path,
    /// Files inside a packaged notebook, by path.
    attachments: HashMap<String, Vec<u8>>,
    sheets: Vec<Sheet>,
    pdfs: Vec<Vec<u8>>,
    pdf_paths: HashMap<String, usize>,
    /// Later PDF backgrounds only give a page number.
    current_pdf: Option<usize>,
    missing_pdf: Option<String>,
    /// Pixmap backgrounds by page, for pages that clone one.
    backdrops: HashMap<usize, Image>,
    pictures: Pictures,
    skipped_maths: usize,
}

fn parse(xml: &str, file: &Path, attachments: HashMap<String, Vec<u8>>) -> Result<Import, Error> {
    let mut reader = Reader::from_str(xml);
    let mut p = Parser {
        file,
        attachments,
        sheets: Vec::new(),
        pdfs: Vec::new(),
        pdf_paths: HashMap::new(),
        current_pdf: None,
        missing_pdf: None,
        backdrops: HashMap::new(),
        pictures: Pictures::default(),
        skipped_maths: 0,
    };
    let mut saw_root = false;
    loop {
        let event = reader.read_event()?;
        let element = match &event {
            Event::Start(e) | Event::Empty(e) => e,
            Event::Eof => break,
            _ => continue,
        };
        let name = element.name();
        let tag = name.into_inner();
        if !saw_root {
            if tag != "xournal" {
                break;
            }
            saw_root = true;
            continue;
        }
        let attrs = Attrs::of(element)?;
        let leaf = matches!(
            tag,
            "stroke" | "text" | "link" | "image" | "teximage" | "title" | "preview"
        );
        let content = if leaf && matches!(event, Event::Start(_)) {
            let raw = reader.read_text(name)?;
            quick_xml::escape::unescape(&raw)?.into_owned()
        } else {
            String::new()
        };
        if tag == "page" {
            p.sheets.push(Sheet {
                width: attrs.number("width").unwrap_or(612.0) * K,
                height: attrs.number("height").unwrap_or(792.0) * K,
                ..Sheet::default()
            });
        } else if !p.sheets.is_empty() {
            p.element(tag, &attrs, &content);
        }
    }
    if !saw_root {
        return Err(Error::Invalid("This isn't a Xournal++ notebook.".into()));
    }
    let mut warnings = Vec::new();
    if let Some(missing) = p.missing_pdf {
        warnings.push(format!(
            "The PDF {missing} wasn't found next to the notebook, so its pages are blank."
        ));
    }
    if p.skipped_maths > 0 {
        warnings.push(format!(
            "{} LaTeX formula(s) couldn't be brought over.",
            p.skipped_maths
        ));
    }
    let page = assemble(crate::stem(file, "Imported"), p.sheets, &p.pdfs, p.pictures)?;
    Ok(Import::page(page, warnings))
}

impl Parser<'_> {
    fn sheet(&mut self) -> &mut Sheet {
        self.sheets.last_mut().expect("inside a page")
    }

    fn element(&mut self, tag: &str, attrs: &Attrs, content: &str) {
        let item: Option<Item> = match tag {
            "background" => {
                self.background(attrs);
                None
            }
            "stroke" => ink(attrs, content).map(Into::into),
            "text" if !content.trim().is_empty() => {
                Some(text(attrs, content, plain_markdown(content)).into())
            }
            "link" if !content.trim().is_empty() => {
                let url = attrs.get("url").unwrap_or_default().replace('>', "%3E");
                let markdown = format!("[{}](<{url}>)", plain_markdown(content));
                Some(text(attrs, content, markdown).into())
            }
            "image" => self.contents(content).and_then(|bytes| {
                let (rect, angle) = placement(attrs, pixel_size(&bytes))?;
                self.place(&bytes, rect, angle).map(Into::into)
            }),
            "teximage" => {
                let math = self.formula(attrs, content);
                self.skipped_maths += usize::from(math.is_none());
                math
            }
            _ => None,
        };
        self.sheet().items.extend(item);
    }

    /// A formula, or the picture of it if Ductus can't read the LaTeX.
    fn formula(&mut self, attrs: &Attrs, content: &str) -> Option<Item> {
        let bytes = self.contents(content).unwrap_or_default();
        let natural = ductus_pdf::first_page_size(&bytes).or_else(|| pixel_size(&bytes));
        let (rect, angle) = placement(attrs, natural)?;
        let math = formula(attrs.get("text").unwrap_or_default(), rect, angle).map(Item::Math);
        math.or_else(|| self.place(&bytes, rect, angle).map(Item::Image))
    }

    fn background(&mut self, attrs: &Attrs) {
        let index = self.sheets.len() - 1;
        match attrs.get("type") {
            Some("solid") => {
                let (pattern, spacing) = match attrs.get("style") {
                    Some("lined" | "ruled") => (PatternStyle::Lined, 24.0),
                    Some("staves") => (PatternStyle::Music, 5.0),
                    Some("graph") => (PatternStyle::Grid, 14.17),
                    Some("isograph") => (PatternStyle::Isometric, 14.17),
                    Some("dotted" | "isodotted") => (PatternStyle::Dotted, 14.17),
                    _ => (PatternStyle::Blank, 14.17),
                };
                let paper = attrs
                    .get("color")
                    .and_then(|c| color(c, PAPER_NAMES))
                    .map_or(PageBackground::default().paper, |c| Rgba { a: 1.0, ..c });
                self.sheet().background = Some(PageBackground {
                    pattern,
                    spacing: spacing * K,
                    paper,
                    ..PageBackground::default()
                });
            }
            Some("pdf") => {
                if let Some(filename) = attrs.get("filename") {
                    self.current_pdf = self.open_pdf(attrs.domain(), filename);
                    if self.current_pdf.is_none() {
                        self.missing_pdf = Some(filename.to_owned());
                    }
                }
                let page = attrs.get("pageno").and_then(leading_number).unwrap_or(1);
                self.sheet().pdf = self.current_pdf.map(|file| (file, page.max(1) - 1));
            }
            Some("pixmap") => {
                let filename = attrs.get("filename").unwrap_or_default();
                let backdrop = if attrs.domain() == "clone" {
                    leading_number(filename).and_then(|page| self.backdrops.get(&page).cloned())
                } else {
                    let (width, height) = (self.sheet().width, self.sheet().height);
                    self.load(attrs.domain(), filename)
                        .and_then(|(_, bytes)| self.pictures.add(&bytes))
                        .map(|source| Image {
                            id: StrokeId(0),
                            source,
                            x: 0.0,
                            y: 0.0,
                            width,
                            height,
                            angle: 0.0,
                        })
                };
                if let Some(image) = backdrop {
                    self.backdrops.insert(index, image.clone());
                    self.sheet().items.insert(0, image.into());
                }
            }
            _ => {}
        }
    }

    fn open_pdf(&mut self, domain: &str, filename: &str) -> Option<usize> {
        let (key, bytes) = self.load(domain, filename)?;
        if let Some(&index) = self.pdf_paths.get(&key) {
            return Some(index);
        }
        self.pdfs.push(bytes);
        self.pdf_paths.insert(key, self.pdfs.len() - 1);
        Some(self.pdfs.len() - 1)
    }

    /// A file the notebook refers to, with a key naming it.
    /// Attached files sit in the package or next to the notebook; others may have moved along with it.
    fn load(&self, domain: &str, filename: &str) -> Option<(String, Vec<u8>)> {
        if let Some(bytes) = self.attachments.get(filename) {
            return Some((filename.to_owned(), bytes.clone()));
        }
        let dir = self.file.parent().unwrap_or(Path::new("."));
        let filename = filename.strip_prefix("file://").unwrap_or(filename);
        let path = Path::new(filename);
        let climbs = path
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir));
        let mut candidates: Vec<PathBuf> = Vec::new();
        if domain == "attach" && !climbs {
            let mut name = self.file.as_os_str().to_owned();
            name.push(".");
            name.push(filename);
            candidates.push(name.into());
        }
        // Xournal++ keeps the PDF or picture a page is drawn over by its absolute path; relative
        // names stay next to the notebook.
        if path.is_absolute() && domain == "absolute" || path.is_relative() && !climbs {
            candidates.push(dir.join(filename));
        }
        if let Some(base) = path.file_name() {
            candidates.push(dir.join(base));
        }
        let path = candidates.into_iter().find(|p| {
            p.metadata()
                .is_ok_and(|m| m.is_file() && m.len() <= crate::MAX_UNPACKED)
        })?;
        let bytes = std::fs::read(&path).ok()?;
        // A notebook may only bring in PDFs and pictures, not any file it names.
        is_pdf_or_picture(&bytes).then(|| (path.to_string_lossy().into_owned(), bytes))
    }

    /// An element's base64 data, or the attachment it points to.
    fn contents(&self, content: &str) -> Option<Vec<u8>> {
        let content = content.trim();
        if content.starts_with("<attachment") {
            let path = content.split("path=\"").nth(1)?.split('"').next()?;
            let path = quick_xml::escape::unescape(path).ok()?;
            return self.load("attach", &path).map(|(_, bytes)| bytes);
        }
        let data: String = content.chars().filter(|c| !c.is_whitespace()).collect();
        base64::engine::general_purpose::STANDARD.decode(data).ok()
    }

    fn place(&mut self, bytes: &[u8], (x, y, w, h): Rect, angle: f64) -> Option<Image> {
        Some(Image {
            id: StrokeId(0),
            source: self.pictures.add(bytes)?,
            x: x * K,
            y: y * K,
            width: w * K,
            height: h * K,
            angle,
        })
    }
}

/// Left, top, width and height in points.
type Rect = (f64, f64, f64, f64);

fn numbers(s: &str) -> Vec<f64> {
    s.split_whitespace()
        .filter_map(|v| v.parse().ok())
        .collect()
}

/// Version 4 gives the corners; version 5 a matrix applied to the natural size.
/// The box before its turn, and the turn in degrees.
fn placement(attrs: &Attrs, natural: Option<(f64, f64)>) -> Option<(Rect, f64)> {
    let corners = ["left", "top", "right", "bottom"].map(|key| attrs.number(key));
    if let [Some(l), Some(t), Some(r), Some(b)] = corners {
        return Some(((l.min(r), t.min(b), (r - l).abs(), (b - t).abs()), 0.0));
    }
    let matrix = <[f64; 6]>::try_from(attrs.numbers("matrix")).ok()?;
    let (w, h) = natural?;
    let (r, angle) = crate::placed(Affine::new(matrix), kurbo::Rect::new(0.0, 0.0, w, h));
    Some(((r.x0, r.y0, r.width(), r.height()), angle))
}

fn leading_number(s: &str) -> Option<usize> {
    let digits: String = s.trim().chars().take_while(char::is_ascii_digit).collect();
    digits.parse().ok()
}

const INK_NAMES: &[(&str, u32)] = &[
    ("black", 0x000000),
    ("blue", 0x3333cc),
    ("red", 0xff0000),
    ("green", 0x008000),
    ("gray", 0x808080),
    ("lightblue", 0x00c0ff),
    ("lightgreen", 0x00ff00),
    ("magenta", 0xff00ff),
    ("orange", 0xff8000),
    ("yellow", 0xffff00),
    ("white", 0xffffff),
];

const PAPER_NAMES: &[(&str, u32)] = &[
    ("white", 0xffffff),
    ("yellow", 0xffff80),
    ("pink", 0xffc0d4),
    ("orange", 0xffc080),
    ("blue", 0xa0e8ff),
    ("green", 0x80ffc0),
];

/// `#rrggbbaa`, `#rrggbb` or one of Xournal's color names.
fn color(s: &str, names: &[(&str, u32)]) -> Option<Rgba> {
    let s = s.trim();
    if !s.starts_with('#') {
        let rgb = names.iter().find(|(name, _)| *name == s)?.1;
        return Rgba::from_hex(&format!("#{rgb:06x}"));
    }
    let (rgb, alpha) = s.split_at_checked(7)?;
    let a = match alpha.len() {
        0 => 1.0,
        2 => f32::from(u8::from_str_radix(alpha, 16).ok()?) / 255.0,
        _ => return None,
    };
    Some(Rgba {
        a,
        ..Rgba::from_hex(rgb)?
    })
}

fn ink(attrs: &Attrs, coords: &str) -> Option<Stroke> {
    let coords = numbers(coords);
    let points = coords.as_chunks::<2>().0;
    if points.is_empty() {
        return None;
    }
    let widths = attrs.numbers("width");
    let nominal = widths.first().copied().filter(|w| *w > 0.0).unwrap_or(1.41);
    // With pressure, each point but the last has its own width.
    let per_point = widths.get(1..).unwrap_or_default();
    let highlighter = attrs.get("tool") == Some("highlighter");
    let mut color = attrs
        .get("color")
        .and_then(|c| color(c, INK_NAMES))
        .unwrap_or(Rgba::BLACK);
    let (tool, width) = if highlighter {
        // Ductus makes highlighters translucent itself.
        color.a = 1.0;
        (Tool::Highlighter, nominal)
    } else {
        (Tool::Pen, per_point.iter().copied().fold(nominal, f64::max))
    };
    let pattern = match attrs.get("style") {
        Some(s) if s.contains("dash") || s.starts_with("cust") => LinePattern::Dashed,
        Some(s) if s.contains("dot") => LinePattern::Dotted,
        _ => LinePattern::Solid,
    };
    let style = StrokeStyle {
        tool,
        color,
        width: width * K,
        pattern,
    };
    let points = points.iter().enumerate().map(|(i, &[x, y])| {
        let own = per_point.get(i).or(per_point.last());
        (x * K, y * K, own.map_or(1.0, |w| pressure_for(w / width)))
    });
    Some(stroke(style, points))
}

fn text(attrs: &Attrs, content: &str, markdown: String) -> TextBox {
    let size = attrs.number("size").unwrap_or(12.0);
    // Version 5 places text by a matrix instead.
    let (x, y) = match (
        attrs.number("x"),
        attrs.number("y"),
        &attrs.numbers("matrix")[..],
    ) {
        (Some(x), Some(y), _) | (_, _, &[_, _, _, _, x, y]) => (x, y),
        _ => (0.0, 0.0),
    };
    // Xournal doesn't store the box; this is a little wider than the text.
    let pad = 8.0;
    let (width, height) = text_size(content, size);
    TextBox {
        id: StrokeId(0),
        markdown,
        x: x * K - pad / 2.0,
        y: y * K - pad / 2.0,
        width: width * K + pad,
        height: height * K + pad,
        angle: 0.0,
        scale: size * K / TextBox::FONT_SIZE,
    }
}

/// The formula as Ductus math, sized to the picture Xournal rendered.
fn formula(source: &str, (x, y, _, h): Rect, angle: f64) -> Option<MathBox> {
    let rendered =
        ductus_math::render(source, ductus_math::Syntax::Latex, ductus_math::BODY_SIZE).ok()?;
    let scale = h / rendered.height.max(0.01);
    Some(MathBox {
        id: StrokeId(0),
        source: source.trim().to_owned(),
        syntax: ductus_math::Syntax::Latex.name().into(),
        x: x * K,
        y: y * K,
        width: rendered.width * scale * K,
        height: rendered.height * scale * K,
        angle,
        scale,
        color: Rgba::BLACK,
    })
}

fn is_pdf_or_picture(bytes: &[u8]) -> bool {
    let webp = bytes.len() > 12 && bytes.starts_with(b"RIFF") && &bytes[8..12] == b"WEBP";
    [
        &b"%PDF-"[..],
        crate::PNG_START,
        b"\xff\xd8\xff",
        b"GIF87a",
        b"GIF89a",
        b"BM",
    ]
    .iter()
    .any(|magic| bytes.starts_with(magic))
        || webp
}

#[cfg(test)]
mod tests;
