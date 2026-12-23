use crate::ffi::qobject::{
    BookmarkRow, ContentsRow, LineJob, PointerSample, PrintoutState, SheetPicture, TextRow,
    TileInfo,
};
use ductus_canvas::{
    Canvas, Device, EraserMode, Fit, Ruler, Sample, TILE_SIZE, TileKey, TileLayer, ToolMode,
};
use ductus_core::{Orientation, PageKind, PageSettings, PaperSize, PatternStyle, Rgba, StrokeId};
use kurbo::{Point, Vec2};
use std::sync::mpsc::{Receiver, TryRecvError, channel};

/// PNG pages with their size in document units, and the PDF's page count.
type Printout = Result<(Vec<(Vec<u8>, Option<(f64, f64)>)>, usize), String>;

/// A printout of more pages would make the page file huge: pictures live inside it.
const PRINTOUT_PAGES: usize = 10;

pub struct CanvasEngine(Canvas, Option<Receiver<Printout>>);

pub fn new_canvas_engine() -> Box<CanvasEngine> {
    Box::new(CanvasEngine(Canvas::new(), None))
}

fn render_printout(pdf: Vec<u8>) -> Printout {
    // 1.5 pixels per unit is 144 dpi: small print stays readable when zoomed in.
    const SCALE: f64 = 1.5;
    const MAX_SIDE: f64 = 2048.0;
    let file = ductus_pdf::PdfFile::open(pdf).map_err(|e| e.to_string())?;
    let sizes = file.page_sizes();
    let mut pages = Vec::new();
    for (index, &(w, h)) in sizes.iter().enumerate().take(PRINTOUT_PAGES) {
        let scale = SCALE.min(MAX_SIDE / w.max(h));
        let pixels = |v: f64| (v * scale).round().max(1.0) as u32;
        let Some(mut pixmap) = tiny_skia::Pixmap::new(pixels(w), pixels(h)) else {
            continue;
        };
        file.render_into(index, &mut pixmap, (0.0, 0.0), scale)
            .map_err(|e| e.to_string())?;
        if let Ok(png) = pixmap.encode_png() {
            pages.push((png, Some((w, h))));
        }
    }
    Ok((pages, sizes.len()))
}

pub fn dark_page_color(rgb: u32) -> u32 {
    let [_, r, g, b] = rgb.to_be_bytes().map(|v| f32::from(v) / 255.0);
    let c = ductus_render::dark_color(Rgba::rgb(r, g, b));
    let [r, g, b] = [c.r, c.g, c.b].map(|v| (v * 255.0).round() as u8);
    u32::from_be_bytes([0xff, r, g, b])
}

fn sample(s: &PointerSample) -> Sample {
    Sample {
        x: s.x,
        y: s.y,
        pressure: s.has_pressure.then_some(s.pressure),
        // Qt reports degrees; the document stores tilt normalized to -1..1.
        tilt_x: s.tilt_x / 90.0,
        tilt_y: s.tilt_y / 90.0,
        time_ms: s.time_ms,
    }
}

const OVERLAY: u8 = 255;

/// `pointer_down` without a stand-in tool.
const NO_TOOL: u8 = 255;

fn tool_mode(tool: u8) -> ToolMode {
    match tool {
        1 => ToolMode::Highlighter,
        2 => ToolMode::Eraser,
        3 => ToolMode::Lasso,
        4 => ToolMode::Hand,
        5 => ToolMode::Space,
        _ => ToolMode::Pen,
    }
}

fn layer(index: u8) -> TileLayer {
    match index {
        0 => TileLayer::Base,
        OVERLAY => TileLayer::Overlay,
        band => TileLayer::Band(band),
    }
}

fn layer_index(layer: TileLayer) -> u8 {
    match layer {
        TileLayer::Base => 0,
        TileLayer::Band(band) => band,
        TileLayer::Overlay => OVERLAY,
    }
}

pub(crate) fn styled(
    mut settings: PageSettings,
    kind: &str,
    landscape: bool,
    pattern: &str,
) -> PageSettings {
    let orientation = if landscape {
        Orientation::Landscape
    } else {
        Orientation::Portrait
    };
    if kind == "endless" {
        settings.kind = PageKind::Endless;
    } else if let Some(size) = PaperSize::from_name(kind) {
        settings.kind = PageKind::Paper { size, orientation };
    }
    if let Some(p) = PatternStyle::from_name(pattern)
        && p != settings.background.pattern
    {
        settings.background.pattern = p;
        settings.background.spacing = p.default_spacing();
    }
    settings
}

impl CanvasEngine {
    pub(crate) fn canvas(&self) -> &Canvas {
        &self.0
    }

    pub(crate) fn canvas_mut(&mut self) -> &mut Canvas {
        &mut self.0
    }

    pub fn page_kind(&self) -> String {
        match self.0.page_settings().kind {
            PageKind::Endless => "endless".into(),
            PageKind::Paper { size, .. } => size.name().into(),
            PageKind::Pdf => "pdf".into(),
        }
    }

    pub fn page_landscape(&self) -> bool {
        matches!(
            self.0.page_settings().kind,
            PageKind::Paper {
                orientation: Orientation::Landscape,
                ..
            }
        )
    }

    pub fn page_pattern(&self) -> String {
        self.0.page_settings().background.pattern.name().into()
    }

    /// 0 narrow, 1 normal, 2 wide.
    pub fn page_spacing(&self) -> u8 {
        let bg = self.0.page_settings().background;
        bg.pattern.spacing_level(bg.spacing) as u8
    }

    pub fn set_page_spacing(&mut self, level: u8) {
        let mut settings = *self.0.page_settings();
        let spacings = settings.background.pattern.spacings();
        settings.background.spacing = spacings[usize::from(level).min(spacings.len() - 1)];
        self.0.set_page_settings(settings);
    }

    pub fn set_page_style(&mut self, kind: &str, landscape: bool, pattern: &str) {
        let settings = *self.0.page_settings();
        if settings.kind == PageKind::Pdf {
            return; // the PDF defines the sheets
        }
        self.0
            .set_page_settings(styled(settings, kind, landscape, pattern));
    }

    pub fn set_pressure_gamma(&mut self, gamma: f64) {
        self.0.set_pressure_gamma(gamma);
    }

    pub fn set_pressure_ignored(&mut self, on: bool) {
        self.0.set_pressure_ignored(on);
    }

    pub fn set_smoothing_level(&mut self, level: u8) {
        self.0.set_smoothing_level(level);
    }

    pub fn set_desk_color(&mut self, r: f32, g: f32, b: f32) {
        self.0.set_desk(Rgba::rgb(r, g, b));
    }

    pub fn set_dark_pages(&mut self, on: bool) {
        self.0.set_dark_pages(on);
    }

    pub fn set_viewport(&mut self, width: f64, height: f64, dpr: f64) {
        self.0.set_viewport(width, height, dpr);
    }

    pub fn bands(&self) -> u32 {
        self.0.bands() as u32
    }

    pub fn frame(&mut self, layer_index: u8) -> Vec<TileInfo> {
        self.0
            .frame_layer(layer(layer_index))
            .into_iter()
            .map(|t| TileInfo {
                layer: self::layer_index(t.key.layer),
                x: t.key.x,
                y: t.key.y,
                generation: t.generation,
                rect_x: t.rect.x0,
                rect_y: t.rect.y0,
                rect_w: t.rect.width(),
                rect_h: t.rect.height(),
            })
            .collect()
    }

    pub fn tile_pixels(&self, layer_index: u8, x: i32, y: i32) -> &[u8] {
        let key = TileKey {
            layer: layer(layer_index),
            x,
            y,
        };
        self.0.tile_pixels(key).unwrap_or_default()
    }

    pub fn tile_size(&self) -> u32 {
        TILE_SIZE
    }

    pub fn pointer_down(&mut self, device: u8, s: &PointerSample, tool: u8) -> bool {
        let device = match device {
            0 => Device::Pen,
            1 => Device::PenEraser,
            2 => Device::Mouse,
            _ => Device::Touch,
        };
        let tool = (tool != NO_TOOL).then(|| tool_mode(tool));
        self.0.pointer_down(device, sample(s), tool)
    }

    pub fn pointer_move(&mut self, samples: &[PointerSample]) {
        let samples: Vec<_> = samples.iter().map(sample).collect();
        self.0.pointer_move(&samples);
    }

    pub fn pointer_up(&mut self) {
        self.0.pointer_up();
    }

    pub fn pointer_cancel(&mut self) {
        self.0.pointer_cancel();
    }

    pub fn is_drawing(&self) -> bool {
        self.0.is_drawing()
    }

    pub fn pan_by(&mut self, dx: f64, dy: f64) {
        self.0.pan_by(dx, dy);
    }

    pub fn zoom_around(&mut self, x: f64, y: f64, zoom: f64) {
        self.0.zoom_around(Point::new(x, y), zoom);
    }

    pub fn set_view(&mut self, zoom: f64, offset_x: f64, offset_y: f64) {
        self.0.set_view(zoom, Vec2::new(offset_x, offset_y));
    }

    pub fn zoom(&self) -> f64 {
        self.0.view().zoom
    }

    pub fn offset_x(&self) -> f64 {
        self.0.view().offset.x
    }

    pub fn offset_y(&self) -> f64 {
        self.0.view().offset.y
    }

    pub fn reset_view(&mut self) {
        self.0.reset_view();
    }

    pub fn set_fit(&mut self, fit: u8) {
        self.0.set_fit(match fit {
            1 => Fit::Width,
            2 => Fit::Page,
            _ => Fit::None,
        });
    }

    pub fn fit(&self) -> u8 {
        match self.0.fit() {
            Fit::None => 0,
            Fit::Width => 1,
            Fit::Page => 2,
        }
    }

    pub fn sheet_count(&self) -> usize {
        self.0.layout().sheet_rects().len()
    }

    pub fn sheet_in_view(&self) -> i32 {
        self.0.sheet_in_view().map_or(-1, |i| i as i32)
    }

    pub fn sheet_rect(&self, index: usize) -> Vec<f64> {
        self.0
            .layout()
            .sheet_rects()
            .get(index)
            .map(|r| vec![r.x0, r.y0, r.width(), r.height()])
            .unwrap_or_default()
    }

    pub fn sheet_state(&self, index: usize) -> u64 {
        self.0.sheet_state(index)
    }

    pub fn sheet_picture(&self, index: usize, width: u32) -> SheetPicture {
        self.0
            .sheet_picture(index, width)
            .map(|p| SheetPicture {
                width: p.width(),
                height: p.height(),
                pixels: p.take(),
            })
            .unwrap_or_default()
    }

    pub fn contents(&self) -> Vec<ContentsRow> {
        let sheets = self.sheet_count();
        self.0
            .contents()
            .into_iter()
            .filter(|&(_, _, sheet)| sheet < sheets)
            .map(|(depth, title, sheet)| ContentsRow {
                depth: depth.into(),
                title,
                sheet: sheet as u32,
            })
            .collect()
    }

    /// `length` 0 puts the ruler away.
    pub fn set_ruler(&mut self, x: f64, y: f64, degrees: f64, length: f64, width: f64) {
        self.0.set_ruler((length > 0.0).then(|| Ruler {
            center: Point::new(x, y),
            angle: degrees.to_radians(),
            length,
            width,
        }));
    }

    pub fn settle(&mut self) {
        self.0.settle();
    }

    pub fn set_tool(&mut self, tool: u8) {
        self.0.set_tool(tool_mode(tool));
    }

    pub fn set_highlighter(&mut self, r: f32, g: f32, b: f32, width: f64) {
        self.0.set_highlighter_color(Rgba::rgb(r, g, b));
        self.0.set_highlighter_width(width);
    }

    pub fn set_pen_pattern(&mut self, name: &str) {
        self.0
            .set_pen_pattern(ductus_core::LinePattern::from_name(name).unwrap_or_default());
    }

    pub fn set_eraser_size(&mut self, radius: f64) {
        self.0.set_eraser_radius(radius);
    }

    pub fn set_eraser_whole_strokes(&mut self, on: bool) {
        self.0.set_eraser_mode(if on {
            EraserMode::Stroke
        } else {
            EraserMode::Partial
        });
    }

    pub fn hold(&mut self) -> String {
        self.0.hold().unwrap_or_default().into()
    }

    pub fn selection_count(&self) -> usize {
        self.0.selection_count()
    }

    pub fn text_rows(&self) -> Vec<TextRow> {
        self.0
            .text_views()
            .into_iter()
            .map(|t| TextRow {
                id: t.id.0,
                markdown: ductus_format::safe_markdown(&t.markdown),
                x: t.screen.x0,
                y: t.screen.y0,
                width: t.screen.width(),
                height: t.screen.height(),
                scale: t.scale,
                selected: t.selected,
                z: t.z,
            })
            .collect()
    }

    pub fn texts_of_page(&self) -> Vec<TextRow> {
        self.0
            .document()
            .texts()
            .iter()
            .map(|t| TextRow {
                id: t.id.0,
                markdown: ductus_format::safe_markdown(&t.markdown),
                x: t.x,
                y: t.y,
                width: t.width,
                height: t.height,
                scale: t.scale,
                selected: false,
                z: 0.0,
            })
            .collect()
    }

    pub fn add_text(&mut self, x: f64, y: f64, width: f64, height: f64, markdown: &str) -> u64 {
        self.0
            .add_text(x, y, width, height, markdown)
            .map_or(0, |id| id.0)
    }

    pub fn follow_move(&mut self, before: &str, page: &str, from: &str, to: &str) -> bool {
        self.0.rewrite_texts(&|markdown| {
            ductus_format::links::follow_move(markdown, before, page, from, to)
        })
    }

    pub fn set_text(&mut self, id: u64, markdown: &str, height: f64) -> bool {
        self.0.set_text(StrokeId(id), markdown, height)
    }

    pub fn set_text_height(&mut self, id: u64, height: f64) {
        self.0.set_text_height(StrokeId(id), height);
    }

    pub fn text_at(&self, x: f64, y: f64) -> u64 {
        let at = self.0.view().to_doc(Point::new(x, y));
        self.0.text_at(at).map_or(0, |id| id.0)
    }

    pub fn to_doc(&self, x: f64, y: f64) -> Vec<f64> {
        let p = self.0.view().to_doc(Point::new(x, y));
        vec![p.x, p.y]
    }

    pub fn begin_math(&mut self, x: f64, y: f64, syntax: &str, r: f32, g: f32, b: f32) {
        let at = self.0.view().to_doc(Point::new(x, y));
        self.0.begin_math(at, syntax, Rgba::rgb(r, g, b));
    }

    pub fn edit_math(&mut self, id: u64) -> Vec<String> {
        self.0
            .edit_math(StrokeId(id))
            .map(|(source, syntax)| vec![source, syntax])
            .unwrap_or_default()
    }

    pub fn set_math_draft(&mut self, source: &str, syntax: &str) -> String {
        self.0.set_math_draft(source, syntax)
    }

    pub fn commit_math(&mut self) -> bool {
        self.0.commit_math()
    }

    pub fn cancel_math(&mut self) {
        self.0.cancel_math();
    }

    pub fn math_at(&self, x: f64, y: f64) -> u64 {
        let at = self.0.view().to_doc(Point::new(x, y));
        self.0.math_at(at).map_or(0, |id| id.0)
    }

    pub fn math_draft_rect(&self) -> Vec<f64> {
        self.0
            .math_draft_screen_rect()
            .map(|r| vec![r.x0, r.y0, r.width(), r.height()])
            .unwrap_or_default()
    }

    pub fn focus_rect(&mut self, x: f64, y: f64, w: f64, h: f64) {
        self.0.focus_rect(kurbo::Rect::new(x, y, x + w, y + h));
    }

    pub fn focus_sheet(&mut self, index: usize) {
        self.0.focus_sheet(index);
    }

    pub fn begin_text_selection(&mut self, x: f64, y: f64) -> bool {
        self.0.begin_text_selection(Point::new(x, y))
    }

    pub fn extend_text_selection(&mut self, x: f64, y: f64) {
        self.0.extend_text_selection(Point::new(x, y));
    }

    pub fn grab_text_selection(&mut self, first: bool) {
        self.0.grab_text_selection(first);
    }

    pub fn select_word(&mut self, x: f64, y: f64) -> bool {
        self.0.select_word(Point::new(x, y))
    }

    pub fn select_sheet_text(&mut self) {
        self.0.select_sheet_text();
    }

    pub fn clear_text_selection(&mut self) {
        self.0.clear_text_selection();
    }

    pub fn selected_text(&self) -> String {
        self.0.selected_text()
    }

    pub fn text_selection_ends(&self) -> Vec<f64> {
        let Some((first, last)) = self.0.text_selection_ends() else {
            return Vec::new();
        };
        [first, last]
            .iter()
            .flat_map(|r| [r.x0, r.y0, r.width(), r.height()])
            .collect()
    }

    pub fn highlight_selected_text(&mut self, r: f32, g: f32, b: f32) {
        self.0.highlight_selected_text(Rgba::rgb(r, g, b));
    }

    pub fn bookmarks(&self) -> Vec<BookmarkRow> {
        self.0
            .bookmarks()
            .into_iter()
            .map(|(b, sheet)| BookmarkRow {
                title: b.title.clone(),
                sheet: sheet.map_or(-1, |s| s as i32),
            })
            .collect()
    }

    pub fn toggle_bookmark(&mut self, sheet: i32) -> i32 {
        let added = self.0.toggle_bookmark(usize::try_from(sheet).ok());
        added.map_or(-1, |i| i as i32)
    }

    pub fn rename_bookmark(&mut self, index: usize, title: &str) {
        self.0.rename_bookmark(index, title);
    }

    pub fn remove_bookmark(&mut self, index: usize) {
        self.0.remove_bookmark(index);
    }

    pub fn focus_bookmark(&mut self, index: usize) {
        self.0.focus_bookmark(index);
    }

    pub fn clear_mark(&mut self) {
        self.0.clear_mark();
    }

    pub fn has_selection_drag(&self) -> bool {
        self.0.transforming()
    }

    pub fn selection_has_ink(&self) -> bool {
        self.0.selection_has_ink()
    }

    pub fn selection_turns(&self) -> bool {
        self.0.selection_turns()
    }

    pub fn selection_rect(&self) -> Vec<f64> {
        self.0
            .selection_screen_rect()
            .map(|r| vec![r.x0, r.y0, r.width(), r.height()])
            .unwrap_or_default()
    }

    pub fn clear_selection(&mut self) {
        self.0.clear_selection();
    }

    pub fn select_all(&mut self) {
        self.0.select_all();
    }

    pub fn delete_selection(&mut self) {
        self.0.delete_selection();
    }

    /// The selected ink as images to read: one per line of text, or one for a formula.
    pub fn selected_ink_ids(&self) -> String {
        self.0
            .selected_ink()
            .iter()
            .map(|s| s.id.0.to_string())
            .collect::<Vec<_>>()
            .join(" ")
    }

    pub fn selection_jobs(&self, math: bool) -> Vec<LineJob> {
        let ink = self.0.selected_ink();
        let job = |png, rect: kurbo::Rect, strokes: &[usize]| LineJob {
            png,
            // The line's strokes, so only lines that were read get replaced.
            key: strokes
                .iter()
                .map(|&i| ink[i].id.0.to_string())
                .collect::<Vec<_>>()
                .join(" "),
            x: rect.x0,
            y: rect.y0,
            w: rect.width(),
            h: rect.height(),
        };
        if math {
            let all: Vec<usize> = (0..ink.len()).collect();
            let rect = ink.iter().map(ductus_ink::bounds).reduce(|a, b| a.union(b));
            return match (ductus_hwr::ink_png(&ink, &all, 896), rect) {
                (Some(png), Some(rect)) => vec![job(png, rect, &all)],
                _ => Vec::new(),
            };
        }
        ductus_hwr::find_lines(&ink)
            .into_iter()
            .filter_map(|line| {
                let png = ductus_hwr::line_png(&ink, &line, 96)?;
                Some(job(png, line.rect, &line.strokes))
            })
            .collect()
    }

    /// The new box's id and bottom-right corner in document units; empty when nothing changed.
    /// `strokes` are the space-separated ids of the ink that was read.
    pub fn replace_ink(&mut self, content: &str, math: bool, strokes: &str) -> Vec<f64> {
        let only: Vec<StrokeId> = strokes
            .split_whitespace()
            .filter_map(|id| id.parse().ok().map(StrokeId))
            .collect();
        self.0
            .replace_ink(content, math, &only)
            .map_or_else(Vec::new, |(id, p)| vec![id.0 as f64, p.x, p.y])
    }

    pub fn copy_selection(&mut self) {
        self.0.copy_selection();
    }

    pub fn cut_selection(&mut self) {
        self.0.cut_selection();
    }

    pub fn paste(&mut self) {
        self.0.paste();
    }

    pub fn can_paste(&self) -> bool {
        self.0.can_paste()
    }

    pub fn insert_picture(&mut self, png: &[u8], x: f64, y: f64) -> bool {
        self.0.insert_picture(png.to_vec(), Some(Point::new(x, y)))
    }

    pub fn start_printout(&mut self, pdf: &[u8]) {
        let (sender, receiver) = channel();
        let pdf = pdf.to_vec();
        std::thread::Builder::new()
            .name("printout".into())
            .spawn(move || {
                let _ = sender.send(crate::guarded(|| render_printout(pdf)));
            })
            .expect("a thread can be started");
        self.1 = Some(receiver);
    }

    pub fn printout_busy(&self) -> bool {
        self.1.is_some()
    }

    pub fn cancel_printout(&mut self) {
        self.1 = None;
    }

    /// The pages of a PDF as pictures one below the other, once they are rendered.
    pub fn take_printout(&mut self, x: f64, y: f64) -> PrintoutState {
        let outcome = match self.1.as_ref().map(Receiver::try_recv) {
            None => return PrintoutState::default(),
            Some(Err(TryRecvError::Empty)) => return PrintoutState::default(),
            Some(Ok(outcome)) => outcome,
            Some(Err(TryRecvError::Disconnected)) => Err(String::new()),
        };
        self.1 = None;
        let Ok((pages, total)) = outcome else {
            return PrintoutState {
                done: true,
                error: true,
                ..PrintoutState::default()
            };
        };
        let placed = pages.len() as u32;
        let ok = self.0.insert_pictures(pages, Some(Point::new(x, y)));
        PrintoutState {
            done: true,
            error: !ok,
            placed,
            total: total as u32,
        }
    }

    pub fn recolor_selection(&mut self, r: f32, g: f32, b: f32, a: f32) {
        self.0.recolor_selection(Rgba { r, g, b, a });
    }

    /// Mirrors the selection across its center; `horizontal` mirrors left and right.
    pub fn flip_selection(&mut self, horizontal: bool) {
        self.0.flip_selection(horizontal);
    }

    /// Turns the selection by quarter turns; positive turns clockwise.
    pub fn rotate_selection(&mut self, quarter_turns: i32) {
        self.0.rotate_selection(quarter_turns);
    }

    /// Moves the selection up or down within its categories:
    /// 0 bring to front, 1 bring forward, 2 send backward, 3 send to back.
    pub fn reorder_selection(&mut self, mode: u8) {
        self.0.reorder_selection(mode);
    }

    pub fn tool(&self) -> u8 {
        match self.0.tool() {
            ToolMode::Pen => 0,
            ToolMode::Highlighter => 1,
            ToolMode::Eraser => 2,
            ToolMode::Lasso => 3,
            ToolMode::Hand => 4,
            ToolMode::Space => 5,
        }
    }

    pub fn set_pen_color(&mut self, r: f32, g: f32, b: f32, a: f32) {
        self.0.set_pen_color(Rgba { r, g, b, a });
    }

    pub fn set_pen_width(&mut self, width: f64) {
        self.0.set_pen_width(width);
    }

    pub fn pen_width(&self) -> f64 {
        self.0.pen().width
    }

    pub fn set_finger_draws(&mut self, on: bool) {
        self.0.set_finger_draws(on);
    }

    pub fn finger_draws(&self) -> bool {
        self.0.finger_draws()
    }

    pub fn undo(&mut self) {
        self.0.undo();
    }

    pub fn redo(&mut self) {
        self.0.redo();
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }

    /// No page open: an empty sheet, without undo.
    pub fn unload(&mut self) {
        self.0.load_document(ductus_core::Document::default());
    }

    pub fn can_undo(&self) -> bool {
        self.0.can_undo()
    }

    pub fn can_redo(&self) -> bool {
        self.0.can_redo()
    }

    pub fn revision(&self) -> u64 {
        self.0.revision()
    }
}
