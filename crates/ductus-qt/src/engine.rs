use crate::ffi::qobject::{
    BookmarkRow, ContentsRow, LineJob, PointerSample, PrintoutState, SelectionPicture,
    SheetPicture, TextRow, TileInfo, WrittenAt,
};
use crate::worker::{guarded, thread};
use ductus_canvas::{
    Canvas, Device, EraserMode, Fit, Ruler, Sample, TILE_SIZE, TextView, TileKey, TileLayer,
    ToolMode,
};
use ductus_core::{
    ItemRef, Moment, Orientation, PageKind, PageSettings, PaperSize, PatternStyle, Rgba, Stroke,
    StrokeId, TextBox,
};
use ductus_render::LinkTarget;
use kurbo::{Point, Rect, Vec2};
use std::sync::mpsc::{Receiver, TryRecvError, channel};

/// PNG pages with their size in document units, and the PDF's page count.
type Printout = Result<(Vec<(Vec<u8>, Option<(f64, f64)>)>, usize), String>;

/// A printout of more pages would make the page file huge: pictures live inside it.
const PRINTOUT_PAGES: usize = 10;

pub struct CanvasEngine(
    Canvas,
    /// The printout being rendered.
    Option<Receiver<Printout>>,
);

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

impl CanvasEngine {
    /// `recording` 0: nothing is being recorded.
    pub fn set_recording_time(&mut self, recording: u64, ms: u32) {
        let at = Moment { recording, ms };
        self.0.set_recording_time((recording != 0).then_some(at));
    }

    pub fn begin_typing(&mut self) {
        self.0.begin_typing();
    }

    /// `recording` 0: the page as it is.
    pub fn set_replay(&mut self, recording: u64, ms: u32) {
        let at = Moment { recording, ms };
        self.0.set_replay((recording != 0).then_some(at));
    }

    pub fn follow_replay(&mut self) -> bool {
        self.0.follow_replay()
    }

    pub fn moment_at(&self, x: f64, y: f64) -> WrittenAt {
        let at = self.0.view().to_doc(Point::new(x, y));
        let moment = self.0.moment_at(at);
        moment.map_or(WrittenAt::default(), |m| WrittenAt {
            recording: m.recording,
            ms: m.ms,
        })
    }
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
        6 => ToolMode::Laser,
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

fn text_row(id: StrokeId, markdown: &str, rect: Rect, angle: f64, scale: f64) -> TextRow {
    TextRow {
        id: id.0,
        markdown: ductus_format::safe_markdown(markdown),
        x: rect.x0,
        y: rect.y0,
        width: rect.width(),
        height: rect.height(),
        angle,
        scale,
        ..TextRow::default()
    }
}

/// Ids as the interface passes them around.
fn joined_ids<'a>(strokes: impl Iterator<Item = &'a Stroke>) -> String {
    let ids: Vec<String> = strokes.map(|s| s.id.0.to_string()).collect();
    ids.join(" ")
}

/// Methods the canvas has under the same name.
macro_rules! forward {
    ($($name:ident($($arg:ident: $ty:ty),*) $(-> $ret:ty)?;)*) => {$(
        pub fn $name(&self $(, $arg: $ty)*) $(-> $ret)? {
            self.0.$name($($arg),*)
        }
    )*};
    (mut $($name:ident($($arg:ident: $ty:ty),*) $(-> $ret:ty)?;)*) => {$(
        pub fn $name(&mut self $(, $arg: $ty)*) $(-> $ret)? {
            self.0.$name($($arg),*)
        }
    )*};
}

fn sides(r: Rect) -> Vec<f64> {
    vec![r.x0, r.y0, r.width(), r.height()]
}

fn or_none(index: Option<usize>) -> i32 {
    index.map_or(-1, |i| i as i32)
}

impl CanvasEngine {
    forward! {
        is_drawing() -> bool;
        laser_shown() -> bool;
        sheet_state(index: usize) -> u64;
        selection_count() -> usize;
        selected_text() -> String;
        selection_has_ink() -> bool;
        selection_flips() -> bool;
        can_paste() -> bool;
        finger_draws() -> bool;
        can_undo() -> bool;
        can_redo() -> bool;
        revision() -> u64;
    }

    forward! { mut
        set_pressure_gamma(gamma: f64);
        set_pressure_ignored(on: bool);
        set_smoothing_level(level: u8);
        set_dark_pages(on: bool);
        set_viewport(width: f64, height: f64, dpr: f64);
        pointer_up();
        pointer_cancel();
        set_laser_strength(strength: f32);
        pan_by(dx: f64, dy: f64);
        reset_view();
        settle();
        set_math_draft(source: &str, syntax: &str) -> String;
        commit_math() -> bool;
        cancel_math();
        focus_sheet(index: usize);
        remember_view();
        go_back();
        forget_views();
        grab_text_selection(first: bool);
        select_sheet_text();
        clear_text_selection();
        rename_bookmark(index: usize, title: &str);
        remove_bookmark(index: usize);
        focus_bookmark(index: usize);
        clear_mark();
        clear_selection();
        select_all();
        delete_selection();
        copy_selection();
        cut_selection();
        paste();
        flip_selection(horizontal: bool);
        rotate_selection(quarter_turns: i32);
        reorder_selection(mode: u8);
        set_pen_width(width: f64);
        set_finger_draws(on: bool);
        undo();
        redo();
        clear() -> bool;
    }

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

    pub fn set_desk_color(&mut self, r: f32, g: f32, b: f32) {
        self.0.set_desk(Rgba::rgb(r, g, b));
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
        or_none(self.0.sheet_in_view())
    }

    pub fn sheet_rect(&self, index: usize) -> Vec<f64> {
        let sheet = self.0.layout().sheet_rects().get(index);
        sheet.copied().map(sides).unwrap_or_default()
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

    pub fn is_selected(&self, id: u64) -> bool {
        self.0.is_selected(StrokeId(id))
    }

    pub fn selection_picture(&self, scale: f64) -> SelectionPicture {
        let Some((p, area)) = self.0.selection_picture(scale) else {
            return SelectionPicture::default();
        };
        SelectionPicture {
            x: area.x0,
            y: area.y0,
            scale: f64::from(p.width()) / area.width(),
            picture: SheetPicture {
                width: p.width(),
                height: p.height(),
                pixels: p.take(),
            },
        }
    }

    pub fn pdf_link_at(&self, x: f64, y: f64) -> bool {
        self.0.pdf_link_at(Point::new(x, y)).is_some()
    }

    pub fn follow_pdf_link(&mut self, x: f64, y: f64) -> String {
        match self.0.pdf_link_at(Point::new(x, y)) {
            Some(LinkTarget::Web(url)) => return url,
            Some(LinkTarget::Sheet { sheet, at }) => self.0.follow_pdf_link(sheet, at),
            None => {}
        }
        String::new()
    }

    pub fn sheet_before(&self) -> i32 {
        self.0.sheet_before().map_or(-1, |s| s as i32)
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

    pub fn text_rows(&self) -> Vec<TextRow> {
        let views = self.0.text_views().into_iter();
        let row = |t: TextView| TextRow {
            selected: t.selected,
            z: t.z,
            ..text_row(t.id, &t.markdown, t.screen, t.angle, t.scale)
        };
        views.map(row).collect()
    }

    pub fn texts_of_page(&self) -> Vec<TextRow> {
        let texts = self.0.document().texts().iter();
        let row = |t: &TextBox| {
            let (rect, _) = ductus_ink::item_box(ItemRef::Text(t));
            text_row(t.id, &t.markdown, rect, t.angle, t.scale)
        };
        texts.map(row).collect()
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
        let at = self.doc_point(x, y);
        self.0.text_at(at).map_or(0, |id| id.0)
    }

    fn doc_point(&self, x: f64, y: f64) -> Point {
        self.0.view().to_doc(Point::new(x, y))
    }

    pub fn to_doc(&self, x: f64, y: f64) -> Vec<f64> {
        let at = self.doc_point(x, y);
        vec![at.x, at.y]
    }

    pub fn begin_math(&mut self, x: f64, y: f64, syntax: &str, r: f32, g: f32, b: f32) {
        let at = self.doc_point(x, y);
        self.0.begin_math(at, syntax, Rgba::rgb(r, g, b));
    }

    pub fn edit_math(&mut self, id: u64) -> Vec<String> {
        self.0
            .edit_math(StrokeId(id))
            .map(|(source, syntax)| vec![source, syntax])
            .unwrap_or_default()
    }

    pub fn math_at(&self, x: f64, y: f64) -> u64 {
        let at = self.doc_point(x, y);
        self.0.math_at(at).map_or(0, |id| id.0)
    }

    pub fn math_draft_rect(&self) -> Vec<f64> {
        self.0
            .math_draft_screen_rect()
            .map(sides)
            .unwrap_or_default()
    }

    pub fn focus_rect(&mut self, x: f64, y: f64, w: f64, h: f64) {
        self.0.focus_rect(Rect::new(x, y, x + w, y + h));
    }

    pub fn begin_text_selection(&mut self, x: f64, y: f64) -> bool {
        self.0.begin_text_selection(Point::new(x, y))
    }

    pub fn extend_text_selection(&mut self, x: f64, y: f64) {
        self.0.extend_text_selection(Point::new(x, y));
    }

    pub fn select_word(&mut self, x: f64, y: f64) -> bool {
        self.0.select_word(Point::new(x, y))
    }

    pub fn text_selection_ends(&self) -> Vec<f64> {
        let ends = self.0.text_selection_ends();
        ends.map_or_else(Vec::new, |(first, last)| {
            [sides(first), sides(last)].concat()
        })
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
                sheet: or_none(sheet),
            })
            .collect()
    }

    pub fn toggle_bookmark(&mut self, sheet: i32) -> i32 {
        or_none(self.0.toggle_bookmark(usize::try_from(sheet).ok()))
    }

    pub fn has_selection_drag(&self) -> bool {
        self.0.transforming()
    }

    pub fn selection_rect(&self) -> Vec<f64> {
        self.0
            .selection_screen_rect()
            .map(sides)
            .unwrap_or_default()
    }

    pub fn selected_ink_ids(&self) -> String {
        joined_ids(self.0.selected_ink().iter())
    }

    /// The selected ink as images to read: one per line of text, or one for a formula.
    pub fn selection_jobs(&self, math: bool) -> Vec<LineJob> {
        let ink = self.0.selected_ink();
        let job = |png, rect: Rect, strokes: &[usize]| LineJob {
            png,
            // The line's strokes, so only lines that were read get replaced.
            key: joined_ids(strokes.iter().map(|&i| &ink[i])),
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

    pub fn insert_picture(&mut self, png: &[u8], x: f64, y: f64) -> bool {
        self.0.insert_picture(png.to_vec(), Some(Point::new(x, y)))
    }

    pub fn start_printout(&mut self, pdf: &[u8]) {
        let (sender, receiver) = channel();
        let pdf = pdf.to_vec();
        thread("printout", move || {
            let _ = sender.send(guarded(|| render_printout(pdf)));
        });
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
            None | Some(Err(TryRecvError::Empty)) => return PrintoutState::default(),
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

    pub fn tool(&self) -> u8 {
        match self.0.tool() {
            ToolMode::Pen => 0,
            ToolMode::Highlighter => 1,
            ToolMode::Eraser => 2,
            ToolMode::Lasso => 3,
            ToolMode::Hand => 4,
            ToolMode::Space => 5,
            ToolMode::Laser => 6,
        }
    }

    pub fn set_pen_color(&mut self, r: f32, g: f32, b: f32, a: f32) {
        self.0.set_pen_color(Rgba { r, g, b, a });
    }

    pub fn pen_width(&self) -> f64 {
        self.0.pen().width
    }

    /// No page open: an empty sheet, without undo.
    pub fn unload(&mut self) {
        self.0.load_document(ductus_core::Document::default());
    }
}
