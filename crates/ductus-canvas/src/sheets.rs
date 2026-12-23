//! Small pictures of the sheets, for the pages panel.

use crate::Canvas;
use crate::math::math_paths;
use ductus_core::{ItemRef, Stroke, StrokeId, Tool};
use ductus_render::{Viewport, skia_color};
use kurbo::{Point, Rect};
use std::collections::HashSet;
use std::hash::{DefaultHasher, Hash, Hasher};
use tiny_skia::{Paint, PathBuilder, Pixmap, Shader, Transform};

impl Canvas {
    fn on_sheet(&self, index: usize) -> Option<(Rect, Vec<crate::stack::Entry>)> {
        let sheet = *self.layout.sheet_rects().get(index)?;
        let entries = &self.stack().entries;
        Some((
            sheet,
            entries
                .iter()
                .filter(|e| e.rect.overlaps(sheet))
                .copied()
                .collect(),
        ))
    }

    /// Changes whenever a sheet's picture would.
    pub fn sheet_state(&self, index: usize) -> u64 {
        let mut hash = DefaultHasher::new();
        let Some((sheet, entries)) = self.on_sheet(index) else {
            return 0;
        };
        // Debug shows every field, the paper and its pattern included.
        format!("{sheet:?}{:?}{}", self.doc.settings(), self.dark_pages).hash(&mut hash);
        for e in entries {
            e.id.0.hash(&mut hash);
            for v in [e.rect.x0, e.rect.y0, e.rect.x1, e.rect.y1] {
                v.to_bits().hash(&mut hash);
            }
            if let Some(i) = self.doc.index_of(e.id) {
                format!("{:?}", self.doc.strokes()[i].style).hash(&mut hash);
            } else if let Some(i) = self.doc.text_index_of(e.id) {
                self.doc.texts()[i].markdown.hash(&mut hash);
            }
        }
        hash.finish()
    }

    /// The sheet `width` pixels wide, without its text boxes, which the frontend draws.
    pub fn sheet_picture(&self, index: usize, width: u32) -> Option<Pixmap> {
        let (sheet, entries) = self.on_sheet(index)?;
        let scale = f64::from(width) / sheet.width();
        let height = (sheet.height() * scale).round().clamp(1.0, 4096.0) as u32;
        let mut pixmap = Pixmap::new(width.max(1), height)?;
        let vp = Viewport {
            origin: sheet.origin(),
            scale,
        };
        let painter = self.painter.as_deref();
        ductus_render::render_page_background(&mut pixmap, &vp, &self.layout, self.desk, painter);
        let shown: HashSet<StrokeId> = entries.iter().map(|e| e.id).collect();
        for item in self.doc.items() {
            if !shown.contains(&item.id()) {
                continue;
            }
            match item {
                ItemRef::Stroke(s) => thin_stroke(&mut pixmap, &vp, s, self.dark_pages),
                ItemRef::Image(i) => self.render_picture(i.id, &mut pixmap, &vp, None),
                ItemRef::Math(m) => {
                    ductus_render::render_strokes(&mut pixmap, &vp, math_paths(m).iter(), None);
                }
                ItemRef::Text(_) => {}
            }
        }
        if self.dark_pages {
            ductus_render::darken(&mut pixmap);
        }
        Some(pixmap)
    }

    /// The PDF's table of contents: depth, title and sheet.
    pub fn contents(&self) -> Vec<(u8, String, usize)> {
        self.painter
            .as_deref()
            .map(ductus_render::SheetPainter::contents)
            .unwrap_or_default()
    }
}

/// At this size a line of one width looks like the ink's outline and is much quicker to draw.
fn thin_stroke(pixmap: &mut Pixmap, vp: &Viewport, stroke: &Stroke, dark_page: bool) {
    let mut path = PathBuilder::new();
    let mut last: Option<Point> = None;
    for (i, p) in stroke.points.iter().enumerate() {
        let at = ((Point::new(p.x, p.y) - vp.origin) * vp.scale).to_point();
        let end = i + 1 == stroke.points.len();
        match last {
            None => {
                path.move_to(at.x as f32, at.y as f32);
                last = Some(at);
            }
            Some(from) if end || (at - from).hypot() >= 1.0 => {
                path.line_to(at.x as f32, at.y as f32);
                last = Some(at);
            }
            Some(_) => {}
        }
    }
    let Some(path) = path.finish() else { return };
    let highlighter = stroke.style.tool == Tool::Highlighter;
    let color = if highlighter && dark_page {
        ductus_render::kept_color(stroke.style.color)
    } else {
        stroke.style.color
    };
    let paint = Paint {
        shader: Shader::SolidColor(skia_color(color)),
        blend_mode: if highlighter {
            tiny_skia::BlendMode::Multiply
        } else {
            tiny_skia::BlendMode::SourceOver
        },
        anti_alias: true,
        ..Paint::default()
    };
    let line = tiny_skia::Stroke {
        width: ((stroke.style.width * vp.scale) as f32).max(0.8),
        line_cap: tiny_skia::LineCap::Round,
        line_join: tiny_skia::LineJoin::Round,
        ..tiny_skia::Stroke::default()
    };
    pixmap.stroke_path(&path, &paint, &line, Transform::identity(), None);
}

#[cfg(test)]
mod tests {
    use crate::Canvas;
    use crate::tests::drag;
    use ductus_core::{Document, Orientation, PageKind, PageSettings, PaperSize};

    #[test]
    fn a_sheet_picture_shows_its_ink_and_changes_with_it() {
        let mut c = Canvas::new();
        c.set_viewport(800.0, 1200.0, 1.0);
        let settings = PageSettings {
            kind: PageKind::Paper {
                size: PaperSize::A5,
                orientation: Orientation::Portrait,
            },
            ..PageSettings::default()
        };
        c.load_document(Document::with_contents(settings, []));
        let before = (c.sheet_state(0), c.sheet_state(1));
        let blank = c.sheet_picture(0, 120).unwrap();
        assert_eq!((blank.width(), blank.height()), (120, 170));
        drag(&mut c, (250.0, 200.0), (500.0, 200.0));
        let inked = c.sheet_picture(0, 120).unwrap();
        let dark = |p: &tiny_skia::Pixmap| p.pixels().iter().filter(|c| c.red() < 200).count();
        assert_eq!(dark(&blank), 0);
        assert!(dark(&inked) > 20, "{}", dark(&inked));
        assert_ne!(c.sheet_state(0), before.0);
        assert_eq!(c.sheet_state(1), before.1, "the next sheet is untouched");
        assert!(c.sheet_picture(9, 120).is_none());
        c.set_dark_pages(true);
        assert_ne!(c.sheet_state(1), before.1);
        let dark = c.sheet_picture(1, 120).unwrap();
        assert!(dark.pixels().iter().all(|c| c.red() < 100 || c.red() > 200));
        assert!(dark.pixels()[60 * 121].red() < 60);
    }
}
