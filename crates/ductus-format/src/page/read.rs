//! Reading pages.

use super::numbers::parse_decimal;
use super::{
    BASE64, DX_NS, FORMAT_VERSION, PNG_DATA, PageFile, RecognizedLine, SVG_NS, is_plain_file_name,
};
use crate::Error;
use base64::Engine as _;
use ductus_core::{
    Bookmark, Document, Image, InkPoint, Item, LinePattern, MathBox, Moment, Orientation, PageKind,
    PageSettings, PaperSize, PatternStyle, Png, Rgba, Stroke, StrokeId, StrokeStyle, TextBox, Tool,
    parse_fingerprints,
};
use quick_xml::NsReader;
use quick_xml::events::{BytesStart, Event};
use quick_xml::name::{Namespace, ResolveResult};
use std::collections::{BTreeMap, HashMap};
use std::str::FromStr;

/// The plain SVG attributes pages are read from.
const READ_SVG_ATTRIBUTES: [&str; 7] =
    ["fill", "fill-opacity", "x", "y", "width", "height", "href"];

/// An element's attributes: Ductus's by name, those above as "svg:…".
struct Attributes(HashMap<String, String>);

impl Attributes {
    fn read(reader: &NsReader<&[u8]>, element: &BytesStart) -> Result<Self, Error> {
        let mut out = HashMap::new();
        for attr in element.attributes() {
            let attr = attr?;
            let (ns, local) = reader.resolver().resolve_attribute(attr.key);
            let key = match ns {
                ResolveResult::Bound(Namespace(n)) if n == DX_NS => local.as_ref().to_owned(),
                // The outlines are most of a page and only for other programs: never read.
                ResolveResult::Unbound if READ_SVG_ATTRIBUTES.contains(&local.as_ref()) => {
                    format!("svg:{}", local.as_ref())
                }
                _ => continue,
            };
            let value = attr.normalized_value(quick_xml::XmlVersion::Implicit1_0)?;
            out.entry(key).or_insert_with(|| value.into_owned());
        }
        Ok(Self(out))
    }

    fn get(&self, key: &str) -> Option<&str> {
        self.0.get(key).map(String::as_str)
    }

    fn take(&mut self, key: &str) -> Option<String> {
        self.0.remove(key)
    }

    fn parse<T: FromStr>(&self, key: &str) -> Option<T> {
        self.get(key)?.parse().ok()
    }

    fn number(&self, key: &str) -> f64 {
        self.parse(key).unwrap_or(0.0)
    }

    fn color(&self, key: &str) -> Option<Rgba> {
        Rgba::from_hex(self.get(key)?)
    }

    fn scale(&self) -> f64 {
        self.parse("scale").filter(|s| *s > 0.0).unwrap_or(1.0)
    }

    /// Its x, y, width and height, if it has them all.
    fn place(&self) -> Option<[f64; 4]> {
        let [x, y, w, h] = ["svg:x", "svg:y", "svg:width", "svg:height"].map(|k| self.parse(k));
        Some([x?, y?, w?, h?])
    }

    fn settings(&self) -> PageSettings {
        let mut settings = PageSettings {
            kind: match self.get("kind") {
                Some("paper") => PageKind::Paper {
                    size: self
                        .get("paper")
                        .and_then(PaperSize::from_name)
                        .unwrap_or(PaperSize::A4),
                    orientation: match self.get("orientation") {
                        Some("landscape") => Orientation::Landscape,
                        _ => Orientation::Portrait,
                    },
                },
                Some("pdf") => PageKind::Pdf,
                _ => PageKind::Endless,
            },
            ..PageSettings::default()
        };
        let bg = &mut settings.background;
        let pattern = self.get("pattern").and_then(PatternStyle::from_name);
        bg.pattern = pattern.unwrap_or(bg.pattern);
        bg.spacing = self.parse("spacing").unwrap_or(bg.spacing);
        bg.paper = self.color("paper-color").unwrap_or(bg.paper);
        bg.ink = self.color("pattern-color").unwrap_or(bg.ink);
        settings
    }

    fn sheets(&self) -> Vec<(f64, f64)> {
        let sheets = self.get("sheets").unwrap_or_default().split_whitespace();
        sheets
            .filter_map(|pair| {
                let (w, h) = pair.split_once(',')?;
                Some((w.parse().ok()?, h.parse().ok()?))
            })
            .collect()
    }

    fn stroke(&self) -> Result<Option<Stroke>, Error> {
        let Some(ink) = self.get("ink") else {
            return Ok(None);
        };
        let points = parse_ink(ink, self.get("tilt").unwrap_or_default())?;
        let mut color = self.color("svg:fill").unwrap_or(Rgba::BLACK);
        color.a = self.parse("svg:fill-opacity").unwrap_or(color.a);
        let style = StrokeStyle {
            tool: match self.get("tool") {
                Some("highlighter") => Tool::Highlighter,
                _ => Tool::Pen,
            },
            color,
            width: self.parse("width").unwrap_or(3.0),
            pattern: self
                .get("line")
                .and_then(LinePattern::from_name)
                .unwrap_or_default(),
        };
        Ok((!points.is_empty()).then_some(Stroke {
            id: StrokeId(0),
            style,
            points,
        }))
    }

    fn math(&mut self) -> Option<MathBox> {
        self.get("math").and(self.get("src"))?;
        Some(MathBox {
            id: StrokeId(0),
            source: self.take("src")?,
            syntax: self.take("math")?,
            x: self.number("x"),
            y: self.number("y"),
            width: self.number("width"),
            height: self.number("height"),
            angle: self.number("angle"),
            scale: self.scale(),
            color: self.color("svg:fill").unwrap_or(Rgba::BLACK),
        })
    }

    fn text(&mut self) -> Option<TextBox> {
        let [x, y, width, height] = self.place()?;
        Some(TextBox {
            id: StrokeId(0),
            markdown: self.take("text")?,
            x,
            y,
            width,
            height,
            angle: self.number("angle"),
            scale: self.scale(),
        })
    }

    fn image(&mut self) -> Option<Image> {
        let [x, y, width, height] = self.place()?;
        Some(Image {
            id: StrokeId(0),
            source: self.take("src")?,
            x,
            y,
            width,
            height,
            angle: self.number("angle"),
        })
    }

    /// The picture an image holds, by name.
    fn picture(&self) -> Option<(String, Png)> {
        let data = self.get("svg:href")?.strip_prefix(PNG_DATA)?;
        Some((
            self.get("src")?.to_owned(),
            BASE64.decode(data).ok()?.into(),
        ))
    }
}

fn parse_ink(ink: &str, tilt: &str) -> Result<Vec<InkPoint>, Error> {
    let mut tilts = tilt.split_whitespace().map(|pair| {
        let (x, y) = pair.split_once(',')?;
        Some((x.parse().ok()?, y.parse().ok()?))
    });
    let mut point = |sample: &str| {
        let (tilt_x, tilt_y) = match tilts.next() {
            Some(tilt) => tilt?,
            None => (0.0, 0.0),
        };
        let mut values = sample.split(',');
        let mut next = || values.next();
        let (x, y, pressure, t) = (next()?, next()?, next()?, next()?);
        next().is_none().then_some(InkPoint {
            x: parse_decimal(x)?,
            y: parse_decimal(y)?,
            pressure: parse_decimal(pressure)? as f32,
            tilt_x,
            tilt_y,
            t: t.parse().ok()?,
        })
    };
    ink.split_whitespace()
        .map(|s| point(s).ok_or_else(|| Error::Invalid(format!("bad ink sample {s:?}"))))
        .collect()
}

fn check_version(root: &Attributes) -> Result<(), Error> {
    match root.parse::<u32>("version").unwrap_or(0) {
        0 => Err(Error::Invalid("not a Ductus page (no dx:version)".into())),
        1..=FORMAT_VERSION => Ok(()),
        version => Err(Error::Invalid(format!(
            "page format {version} is newer than this app ({FORMAT_VERSION})"
        ))),
    }
}

/// Elements without Ductus data are ignored (and dropped on the next save).
pub fn read_page(svg: &str) -> Result<PageFile, Error> {
    let mut reader = NsReader::from_str(svg);
    let mut root = None;
    // In file order, which is the stacking order.
    let mut items: Vec<(Item, Option<Moment>)> = Vec::new();
    let mut recognized = Vec::new();
    let mut bookmarks = Vec::new();
    let mut pictures = BTreeMap::new();
    loop {
        let event = reader.read_event()?;
        let element = match &event {
            Event::Start(e) | Event::Empty(e) => e,
            Event::Eof => break,
            _ => continue,
        };
        let (ns, local) = reader.resolver().resolve_element(element.name());
        if !matches!(ns, ResolveResult::Bound(Namespace(n)) if n == SVG_NS) {
            continue;
        }
        let mut dx = Attributes::read(&reader, element)?;
        let at: Option<Moment> = dx.parse("at");
        match local.as_ref() {
            "svg" if root.is_none() => {
                check_version(&dx)?;
                root = Some(dx);
            }
            "path" => items.extend(dx.stroke()?.map(|i| (Item::Stroke(i), at))),
            "text" if matches!(event, Event::Start(_)) => {
                let Some(key) = dx.take("key") else { continue };
                let raw = reader.read_text(element.name())?;
                let [x, y, w, h] = ["x", "y", "w", "h"].map(|k| dx.number(k));
                recognized.push(RecognizedLine {
                    key,
                    text: quick_xml::escape::unescape(&raw)?.into_owned(),
                    rect: (x, y, w, h),
                    lang: dx.take("lang"),
                    ink: dx
                        .get("strokes")
                        .map(parse_fingerprints)
                        .unwrap_or_default(),
                });
            }
            "g" => {
                if let (Some(title), Some(x), Some(y)) =
                    (dx.get("bookmark"), dx.parse("x"), dx.parse("y"))
                {
                    let title = title.to_owned();
                    bookmarks.push(Bookmark { x, y, title });
                } else {
                    items.extend(dx.math().map(|i| (Item::Math(i), at)));
                }
            }
            "foreignObject" => items.extend(dx.text().map(|i| (Item::Text(i), at))),
            "image" => {
                pictures.extend(dx.picture());
                items.extend(dx.image().map(|i| (Item::Image(i), at)));
            }
            _ => {}
        }
    }
    let root = root.ok_or_else(|| Error::Invalid("no <svg> root element".into()))?;
    let settings = root.settings();
    // Pages come from other devices and apps: the id names the page's history folder and the PDF
    // is a file next to it, so neither may be a path.
    let id = root.get("id").filter(|id| crate::is_page_id(id));
    let pdf = root.get("pdf").filter(|p| is_plain_file_name(p));
    let mut document = Document::with_timed_items(settings, items);
    document.set_pdf_sheets(root.sheets());
    document.set_bookmarks(bookmarks);
    Ok(PageFile {
        id: id.map_or_else(crate::new_id, str::to_owned),
        document,
        pdf: pdf
            .filter(|_| settings.kind == PageKind::Pdf)
            .map(str::to_owned),
        recognized,
        pictures,
    })
}
