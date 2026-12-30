#[cxx_qt::bridge]
pub mod qobject {
    #[derive(Debug, Clone, Copy)]
    struct PointerSample {
        x: f64,
        y: f64,
        pressure: f64,
        has_pressure: bool,
        tilt_x: f64,
        tilt_y: f64,
        time_ms: u32,
    }

    /// `layer`: 0 = base, 1 = live overlay.
    #[derive(Debug, Clone, Copy)]
    struct TileInfo {
        layer: u8,
        x: i32,
        y: i32,
        generation: u64,
        rect_x: f64,
        rect_y: f64,
        rect_w: f64,
        rect_h: f64,
    }

    #[derive(Debug, Default)]
    struct TreeRow {
        depth: u32,
        is_folder: bool,
        is_pdf: bool,
        is_file: bool,
        name: String,
        path: String,
        subtitle: String,
        color: String,
        has_children: bool,
        expanded: bool,
        conflict: bool,
        pinned: bool,
        /// A shortcut under Favorites or Recent.
        quick: bool,
        /// Notebooks view: "favorites", "recent" or "notebooks".
        section: String,
        is_notebook: bool,
        /// A notebook folder's name under Notebooks.
        notebook_name: String,
        /// Under Notebooks, a folder inside a notebook: "section", or "group" when it holds sections.
        kind: String,
        /// A row that adds to the notebook at `path`: "page" while it is empty, "section".
        placeholder: String,
    }

    /// A folder things can go to; `notebook` is its name as one, if it is.
    #[derive(Debug, Default)]
    struct PlaceRow {
        path: String,
        name: String,
        notebook: String,
    }

    /// Something deleted; `deleted` is in milliseconds since the epoch.
    #[derive(Debug, Default)]
    struct TrashRow {
        id: String,
        name: String,
        /// The folder it was in, as "Math › Analysis"; "" for the top level.
        location: String,
        /// "page", "pdf", "folder" or "file".
        kind: String,
        deleted: u64,
    }

    #[derive(Debug, Default)]
    struct TextRow {
        id: u64,
        markdown: String,
        x: f64,
        y: f64,
        width: f64,
        height: f64,
        /// Clockwise degrees about the centre.
        angle: f64,
        scale: f64,
        selected: bool,
        /// Stacking among the layers: layer n is at 2n.
        z: f64,
    }

    /// Text boxes to lay out together on a page of this size at this place of the document.
    struct TextPage {
        x: f64,
        y: f64,
        width: f64,
        height: f64,
        texts: Vec<u64>,
    }

    /// A sheet drawn small, as premultiplied RGBA.
    #[derive(Debug, Default)]
    struct SheetPicture {
        width: u32,
        height: u32,
        pixels: Vec<u8>,
    }

    /// The selection without its text boxes; its corner in document units.
    #[derive(Debug, Default)]
    struct SelectionPicture {
        picture: SheetPicture,
        x: f64,
        y: f64,
        /// Pixels per document unit.
        scale: f64,
    }

    /// When ink was written: how far into which recording; `recording` 0 if during none.
    #[derive(Debug, Default)]
    struct WrittenAt {
        recording: u64,
        ms: u32,
    }

    /// Where a link leads: `kind` "page", "missing" (with `trash_id`, if it is there), "web"
    /// (`path` is the address) or "" for nowhere; `sheet` -1: no page of a PDF named.
    #[derive(Debug, Default)]
    struct LinkTarget {
        kind: String,
        path: String,
        sheet: i32,
        trash_id: String,
    }

    /// `sheet` -1: the page has none.
    #[derive(Debug, Default)]
    struct BookmarkRow {
        title: String,
        sheet: i32,
    }

    /// A page of a PDF being arranged: which it was, how many quarter turns clockwise it gets,
    /// and whether it is a new empty one of that size.
    struct SheetMove {
        from: u32,
        turns: u8,
        blank: bool,
    }

    /// An entry of a PDF's table of contents.
    struct ContentsRow {
        depth: u32,
        title: String,
        sheet: u32,
    }

    /// `w` < 0: no box; `page` -1: no page.
    #[derive(Debug, Default)]
    struct SearchHit {
        path: String,
        title: String,
        location: String,
        kind: String,
        page: i64,
        x: f64,
        y: f64,
        w: f64,
        h: f64,
        /// The match is between \u{1} and \u{2}.
        snippet: String,
        /// Not what was looked for, but handwriting that was maybe misread; after all others.
        similar: bool,
    }

    /// A `#tag`, without its sign, and how many pages have it.
    #[derive(Debug, Default)]
    struct TagRow {
        name: String,
        pages: usize,
    }

    #[derive(Debug, Default)]
    struct RecognitionResult {
        page: String,
        key: String,
        text: String,
        x: f64,
        y: f64,
        w: f64,
        h: f64,
        lang: String,
    }

    #[derive(Debug, Default)]
    struct LineJob {
        key: String,
        x: f64,
        y: f64,
        w: f64,
        h: f64,
        png: Vec<u8>,
    }

    extern "Rust" {
        type RecognitionHandle;
        fn open_recognizer() -> Box<RecognitionHandle>;
        /// Built-in recognizers use about this share of the processor's cores, in percent.
        fn set_processor_share(percent: u32);
        /// Recognition pauses between lines while the user is busy.
        fn user_active(self: &RecognitionHandle);
        /// `kind`: "off", "builtin" (models in `dir`) or "fixed:<text>" (tests).
        fn configure(self: &RecognitionHandle, kind: &str, dir: &str, model: &str);
        fn pending(self: &RecognitionHandle) -> usize;
        fn take_results(self: &RecognitionHandle) -> Vec<RecognitionResult>;
        fn last_error(self: &RecognitionHandle) -> String;
    }

    #[derive(Debug, Default)]
    struct UpdateState {
        busy: bool,
        latest: String,
        notes: String,
        page: String,
        error: String,
        received: u64,
        total: u64,
        file: String,
    }

    /// A PDF printout once its pages are rendered: `placed` of the PDF's `total` pages went in.
    #[derive(Debug, Default)]
    struct PrintoutState {
        done: bool,
        error: bool,
        placed: u32,
        total: u32,
    }

    /// A page written by the saving thread; `error` is "" when it was saved.
    #[derive(Debug, Default)]
    struct SavedPage {
        path: String,
        error: String,
        /// It held the user's changes, not only read handwriting.
        edited: bool,
    }

    /// `root` is the page or folder created; `page` the first page in it, if any.
    #[derive(Debug, Default)]
    struct ImportResult {
        root: String,
        page: String,
        warnings: String,
    }

    /// An import that has been read; `kind` is "notebook", "section", "page" or "file".
    #[derive(Debug, Default)]
    struct ImportSummary {
        ready: bool,
        error: String,
        kind: String,
        name: String,
        pages: u32,
        sections: u32,
    }

    #[derive(Debug, Default)]
    struct ConvertState {
        busy: bool,
        result: String,
        /// Ids of the strokes that were read as `result`, space-separated.
        strokes: String,
        error: String,
    }

    #[derive(Debug, Default)]
    struct ModelRow {
        id: String,
        title: String,
        size: u64,
        installed: bool,
    }

    /// A handwriting language: its `hwr/lang` code, English and own name, the model reading it.
    #[derive(Debug, Default)]
    struct LanguageRow {
        code: String,
        english: String,
        native: String,
        model: String,
    }

    /// `busy` is the id of the model being downloaded, or empty.
    #[derive(Debug, Default)]
    struct ModelsState {
        busy: String,
        received: u64,
        total: u64,
        error: String,
    }

    extern "Rust" {
        type ConvertHandle;
        fn open_converter() -> Box<ConvertHandle>;
        fn start(
            self: &ConvertHandle,
            kind: &str,
            dir: &str,
            model: &str,
            lang: &str,
            jobs: Vec<LineJob>,
        );
        fn state(self: &ConvertHandle) -> ConvertState;

        type ImportHandle;
        fn open_importer() -> Box<ImportHandle>;
        fn can_import(file: &str) -> bool;
        fn start(self: &ImportHandle, file: &str);
        fn busy(self: &ImportHandle) -> bool;
        fn summary(self: &ImportHandle) -> ImportSummary;
        fn discard(self: &ImportHandle);

        type ModelsHandle;
        fn open_models() -> Box<ModelsHandle>;
        fn model_rows(dir: &str) -> Vec<ModelRow>;
        fn remove_model(dir: &str, id: &str) -> String;
        fn languages() -> Vec<LanguageRow>;
        fn text_models(langs: &str) -> Vec<String>;
        fn locale_language(locale: &str) -> String;
        fn install(self: &ModelsHandle, dir: &str, id: &str);
        fn cancel(self: &ModelsHandle);
        fn state(self: &ModelsHandle) -> ModelsState;
    }

    extern "Rust" {
        type RecorderHandle;
        /// `rate`: samples a second of what is pushed.
        fn create_recorder(path: &str, rate: u32) -> Result<Box<RecorderHandle>>;
        fn push(self: &mut RecorderHandle, samples: &[f32]) -> Result<()>;
        fn millis(self: &RecorderHandle) -> u64;
        fn level(self: &RecorderHandle) -> f32;
        fn finish_recorder(recorder: Box<RecorderHandle>) -> Result<()>;

        type PlayerHandle;
        /// `rate`: samples a second of what `read` gives.
        fn open_player(path: &str, rate: u32) -> Result<Box<PlayerHandle>>;
        fn length(self: &PlayerHandle) -> u64;
        fn position(self: &PlayerHandle) -> u64;
        fn seek(self: &mut PlayerHandle, ms: u64) -> Result<()>;
        fn set_speed(self: &mut PlayerHandle, speed: f64) -> Result<()>;
        fn set_improved(self: &mut PlayerHandle, on: bool) -> Result<()>;
        /// How many samples there were; 0 at the end.
        fn read(self: &mut PlayerHandle, out: &mut [f32]) -> Result<usize>;
    }

    extern "Rust" {
        type UpdateHandle;
        fn open_updater() -> Box<UpdateHandle>;
        fn update_is_newer(latest: &str, current: &str) -> bool;
        fn check(self: &UpdateHandle, feed: &str, current: &str);
        fn download(self: &UpdateHandle, suffix: &str, dir: &str);
        fn cancel(self: &UpdateHandle);
        fn asset_url(self: &UpdateHandle, suffix: &str) -> String;
        fn state(self: &UpdateHandle) -> UpdateState;
    }

    extern "Rust" {
        type SearchHandle;
        fn open_search(cache_dir: &str, root: &str, data_dir: &str) -> Result<Box<SearchHandle>>;
        fn refresh(self: &SearchHandle);
        fn reindex(self: &SearchHandle, path: &str);
        fn indexing(self: &SearchHandle) -> bool;
        fn index_progress(self: &SearchHandle) -> Vec<u64>;
        fn index_error(self: &SearchHandle) -> String;
        /// Reads scanned pages for search from now on; `kind` "off" doesn't.
        fn read_scans(self: &SearchHandle, kind: &str, dir: &str, langs: &str);
        /// The user scrolled, wrote or typed just now: scanned pages wait.
        fn user_active(self: &SearchHandle);
        fn scans_left(self: &SearchHandle) -> usize;
        fn scan_error(self: &SearchHandle) -> String;
        /// `scope`: "all", "names", "todos" (open checklist items) or "page" (only `page`).
        fn search(
            self: &SearchHandle,
            query: &str,
            scope: &str,
            page: &str,
            limit: usize,
        ) -> Vec<SearchHit>;
        /// The tags starting with `start`, the most used first; `page` "" for all pages.
        fn tags(self: &SearchHandle, start: &str, page: &str) -> Vec<TagRow>;
        /// The pages and PDFs named like this; all for "".
        fn pages_named(self: &SearchHandle, query: &str, limit: usize) -> Vec<SearchHit>;
        /// The pages whose links change when `path` is renamed or moved; ask before that.
        fn linked_pages(self: &SearchHandle, library: &LibraryHandle, path: &str) -> Vec<String>;
    }

    extern "Rust" {
        type LibraryHandle;

        /// `data_dir` holds each library's history and trash.
        fn open_library(root: &str, data_dir: &str) -> Result<Box<LibraryHandle>>;
        /// Moves a library's notes to another folder, with their history and trash.
        fn relocate_library(from: &str, to: &str, data_dir: &str) -> Result<()>;
        /// Joins exported page PDFs into one file.
        fn merge_pdf_files(files: Vec<String>, target: &str) -> Result<()>;
        /// A Ductus page rather than some other drawing.
        fn is_page(file: &str) -> bool;
        /// This library's own folder inside the app's data folder.
        fn data_dir(self: &LibraryHandle) -> String;
        fn root(self: &LibraryHandle) -> String;
        fn is_empty(self: &LibraryHandle) -> Result<bool>;
        /// `flags`: 1 notes, 2 PDFs, 4 other files, 8 hide folders without those; `focus` "" for all.
        /// `keep` shows a new folder whatever the filter.
        fn rows(
            self: &LibraryHandle,
            expanded: &str,
            flags: u8,
            notebooks: bool,
            focus: &str,
            keep: &str,
        ) -> Result<Vec<TreeRow>>;
        fn set_pinned(self: &LibraryHandle, path: &str, pinned: bool) -> Result<()>;
        /// Reorders the notebook list only; `focus` as for `rows`.
        fn move_notebook(self: &LibraryHandle, path: &str, delta: i32, focus: &str) -> Result<()>;
        /// `name` "" makes it a plain folder again.
        fn set_notebook(self: &LibraryHandle, folder: &str, name: &str) -> Result<()>;
        fn notebook_name(self: &LibraryHandle, folder: &str) -> String;
        /// The notebook a page or folder belongs to, or "".
        fn notebook_of(self: &LibraryHandle, path: &str) -> String;
        fn add_recent(self: &LibraryHandle, page: &str) -> Result<()>;
        fn clear_recent(self: &LibraryHandle) -> Result<()>;
        /// Where a new page can go: notebooks and their sections, named "Notebook › Section".
        fn page_targets(self: &LibraryHandle) -> Vec<PlaceRow>;
        /// Every notebook, in the user's order.
        fn notebook_list(self: &LibraryHandle) -> Vec<PlaceRow>;
        fn subfolders(self: &LibraryHandle, folder: &str) -> Vec<PlaceRow>;
        fn absolute_path(self: &LibraryHandle, path: &str) -> String;
        fn import_page(self: &LibraryHandle, parent: &str, file: &str) -> Result<String>;
        fn unique_name(self: &LibraryHandle, parent: &str, base: &str) -> String;
        fn create_folder(self: &LibraryHandle, parent: &str, name: &str) -> Result<String>;
        fn create_page(
            self: &mut LibraryHandle,
            parent: &str,
            name: &str,
            like: &CanvasEngine,
        ) -> Result<String>;
        fn create_page_styled(
            self: &mut LibraryHandle,
            parent: &str,
            name: &str,
            like: &CanvasEngine,
            kind: &str,
            landscape: bool,
            pattern: &str,
        ) -> Result<String>;
        fn rename(self: &mut LibraryHandle, path: &str, name: &str) -> Result<String>;
        /// `index` < 0 appends.
        fn move_to(
            self: &mut LibraryHandle,
            path: &str,
            parent: &str,
            index: i32,
        ) -> Result<String>;
        /// Loads a page that isn't open, to change and save it; `close_aside` ends that.
        fn open_aside(
            self: &mut LibraryHandle,
            path: &str,
            canvas: &mut CanvasEngine,
        ) -> Result<()>;
        fn close_aside(self: &mut LibraryHandle);
        /// `sheet` of a PDF, or -1.
        fn link_url(self: &LibraryHandle, page: &str, target: &str, sheet: i32) -> String;
        fn link_target(self: &LibraryHandle, page: &str, url: &str) -> LinkTarget;
        /// The links in a text box on `page` whose page is gone.
        fn missing_links(self: &LibraryHandle, page: &str, markdown: &str) -> Vec<String>;
        /// Returns the trash id `restore` takes.
        fn remove(self: &mut LibraryHandle, path: &str) -> Result<String>;
        /// The pages and PDFs in a folder and its subfolders, in tree order.
        fn pages_in(self: &LibraryHandle, folder: &str) -> Result<Vec<String>>;
        /// Newest first.
        fn trash_rows(self: &LibraryHandle) -> Result<Vec<TrashRow>>;
        fn restore(self: &mut LibraryHandle, id: &str) -> Result<String>;
        fn purge(self: &LibraryHandle, id: &str) -> Result<()>;
        fn empty_trash(self: &LibraryHandle) -> Result<()>;
        /// Earlier versions of a page or PDF, newest first, in milliseconds since the epoch.
        fn versions(self: &LibraryHandle, path: &str) -> Result<Vec<u64>>;
        fn restore_version(self: &mut LibraryHandle, path: &str, saved: u64) -> Result<()>;
        /// What `path` is a sync tool's conflict copy of, or "".
        fn conflict_original(self: &LibraryHandle, path: &str) -> String;
        /// The original gets the copy's contents; what it held becomes a version.
        fn keep_conflict_copy(self: &mut LibraryHandle, original: &str, copy: &str) -> Result<()>;
        /// Adds to the open page what `copy` has and it lacks; gives how many items that were.
        fn combine_with(
            self: &LibraryHandle,
            copy: &str,
            canvas: &mut CanvasEngine,
        ) -> Result<usize>;
        fn copy_version(self: &LibraryHandle, path: &str, saved: u64, name: &str)
        -> Result<String>;
        fn set_color(self: &LibraryHandle, path: &str, color: &str) -> Result<()>;
        fn open_page(self: &LibraryHandle) -> String;
        fn page_file(self: &LibraryHandle, path: &str) -> String;
        fn load_into(self: &mut LibraryHandle, path: &str, canvas: &mut CanvasEngine)
        -> Result<()>;
        /// Queues the save; `take_saved` reports when it is written.
        /// `text_layer`: the text boxes laid out, for a PDF written on directly. Not `edited`:
        /// only read handwriting is new, which never replaces a file changed elsewhere.
        fn save_from(
            self: &mut LibraryHandle,
            canvas: &CanvasEngine,
            text_layer: &[u8],
            edited: bool,
        ) -> Result<()>;
        /// Another program wrote the open or parked page since we read or wrote it.
        fn changed_on_disk(self: &LibraryHandle, path: &str) -> bool;
        /// A save since last asked kept another device's version as a conflict copy.
        fn take_conflict(self: &LibraryHandle) -> bool;
        fn take_saved(self: &LibraryHandle) -> Vec<SavedPage>;
        /// Saves are still being written.
        fn saving(self: &LibraryHandle) -> bool;
        fn wait_saved(self: &LibraryHandle);
        fn close_page(self: &mut LibraryHandle);
        /// The open page and the one in the other half of a split view trade places.
        fn swap_open(self: &mut LibraryHandle);
        fn parked_page(self: &LibraryHandle) -> String;
        /// The open page's PDF with these pages, in this order; reload the page afterwards.
        fn arrange_sheets(
            self: &mut LibraryHandle,
            canvas: &CanvasEngine,
            sheets: Vec<SheetMove>,
        ) -> Result<()>;
        /// Adds the pages of a PDF file after a sheet of the open one; returns how many. Reload
        /// the page afterwards.
        fn insert_pdf(
            self: &mut LibraryHandle,
            canvas: &CanvasEngine,
            file: &str,
            after: u32,
        ) -> Result<u32>;
        /// Goes back one `arrange_sheets`, or forward again; reload the page afterwards.
        fn undo_sheets(self: &mut LibraryHandle, redo: bool) -> Result<()>;
        fn can_undo_sheets(self: &LibraryHandle) -> bool;
        fn can_redo_sheets(self: &LibraryHandle) -> bool;
        /// After an edit; does nothing if that was only undone or redone.
        fn drop_sheet_redo(self: &mut LibraryHandle, canvas: &CanvasEngine);
        fn relink_sheets(self: &mut LibraryHandle, before: &str, page: &str, from: &str, to: &str);
        /// Queues the open page's unread lines; their images are drawn on the recognizer's thread.
        fn queue_recognition(
            self: &mut LibraryHandle,
            canvas: &CanvasEngine,
            recognizer: &RecognitionHandle,
            lang: &str,
        ) -> usize;
        /// True when the line is on the open page, which then needs saving.
        #[allow(clippy::too_many_arguments)]
        fn apply_recognition(
            self: &mut LibraryHandle,
            page: &str,
            key: &str,
            text: &str,
            x: f64,
            y: f64,
            w: f64,
            h: f64,
            lang: &str,
        ) -> Result<bool>;
        /// Where to record for a page: a file outside the library, so that sync tools leave it
        /// alone until it is finished.
        fn begin_recording(self: &LibraryHandle, page: &str, id: u64) -> Result<String>;
        /// The page being recorded was renamed or moved.
        fn note_recording(self: &LibraryHandle, page: &str, id: u64) -> Result<()>;
        /// Moves a finished recording to its page, which it returns; "" if there was no sound.
        fn keep_recording(
            self: &mut LibraryHandle,
            id: u64,
            name: &str,
            like: &CanvasEngine,
        ) -> Result<String>;
        /// Those a crash left behind.
        fn unfinished_recordings(self: &LibraryHandle) -> Vec<u64>;
        fn recordings(self: &LibraryHandle, page: &str) -> Vec<u64>;
        fn recording_file(self: &LibraryHandle, page: &str, id: u64) -> String;
        fn remove_recording(self: &LibraryHandle, page: &str, id: u64) -> Result<()>;
        /// Saves what was read into `parent` as `name`; a taken name gets a number.
        fn finish_import(
            self: &mut LibraryHandle,
            importer: &ImportHandle,
            parent: &str,
            name: &str,
        ) -> Result<ImportResult>;
        fn import_pdf(
            self: &mut LibraryHandle,
            parent: &str,
            file: &str,
            annotate: bool,
        ) -> Result<String>;
        fn export_pdf(
            self: &LibraryHandle,
            target: &str,
            canvas: &CanvasEngine,
            overlay: &[u8],
        ) -> Result<()>;
        fn export_areas(self: &LibraryHandle, canvas: &CanvasEngine) -> Vec<f64>;
        /// What `overlay` and `text_layer` consist of, page by page.
        fn text_pages(self: &LibraryHandle, canvas: &CanvasEngine, in_place: bool)
        -> Vec<TextPage>;
        fn pdf_support_problem() -> String;
        fn pdf_text(path: &str) -> String;
        fn pdf_page_count(path: &str) -> usize;

        type PrintJob;
        fn print_job(
            self: &LibraryHandle,
            canvas: &CanvasEngine,
            overlay: &[u8],
        ) -> Result<Box<PrintJob>>;
        fn print_page_count(self: &PrintJob) -> usize;
        fn print_page_aspect(self: &PrintJob, index: usize) -> f64;
        fn print_page_pixels(
            self: &PrintJob,
            index: usize,
            width: u32,
            height: u32,
        ) -> Result<Vec<u8>>;
    }

    extern "Rust" {
        type CanvasEngine;

        fn new_canvas_engine() -> Box<CanvasEngine>;

        fn set_viewport(self: &mut CanvasEngine, width: f64, height: f64, dpr: f64);
        /// One layer's tiles: 0 the page, 1… the bands above text boxes, 255 the overlay.
        fn frame(self: &mut CanvasEngine, layer: u8) -> Vec<TileInfo>;
        /// Layers stacked between text boxes, the page included.
        fn bands(self: &CanvasEngine) -> u32;
        fn tile_pixels(self: &CanvasEngine, layer: u8, x: i32, y: i32) -> &[u8];
        fn tile_size(self: &CanvasEngine) -> u32;

        /// `device`: 0 = pen, 1 = pen eraser end, 2 = mouse, 3 = touch. `tool` (as in
        /// `set_tool`) stands in for the chosen one during this stroke; 255 keeps it.
        fn pointer_down(
            self: &mut CanvasEngine,
            device: u8,
            sample: &PointerSample,
            tool: u8,
        ) -> bool;
        fn pointer_move(self: &mut CanvasEngine, samples: &[PointerSample]);
        fn pointer_up(self: &mut CanvasEngine);
        fn pointer_cancel(self: &mut CanvasEngine);
        fn laser_shown(self: &CanvasEngine) -> bool;
        fn set_laser_strength(self: &mut CanvasEngine, strength: f32);
        fn is_drawing(self: &CanvasEngine) -> bool;

        fn pan_by(self: &mut CanvasEngine, dx: f64, dy: f64);
        fn zoom_around(self: &mut CanvasEngine, x: f64, y: f64, zoom: f64);
        fn set_view(self: &mut CanvasEngine, zoom: f64, offset_x: f64, offset_y: f64);
        fn zoom(self: &CanvasEngine) -> f64;
        fn offset_x(self: &CanvasEngine) -> f64;
        fn offset_y(self: &CanvasEngine) -> f64;
        fn reset_view(self: &mut CanvasEngine);
        fn settle(self: &mut CanvasEngine);
        /// 0 none, 1 width, 2 page; it stays until the user zooms.
        fn set_fit(self: &mut CanvasEngine, fit: u8);
        fn fit(self: &CanvasEngine) -> u8;
        /// 0 on an endless page.
        fn sheet_count(self: &CanvasEngine) -> usize;
        /// The sheet in the middle of the view, -1 without sheets.
        fn sheet_in_view(self: &CanvasEngine) -> i32;
        /// x, y, width and height in document units.
        fn sheet_rect(self: &CanvasEngine, index: usize) -> Vec<f64>;
        /// Changes when the sheet's picture would.
        fn sheet_state(self: &CanvasEngine, index: usize) -> u64;
        /// Without the text boxes, which Qt draws.
        fn sheet_picture(self: &CanvasEngine, index: usize, width: u32) -> SheetPicture;
        fn is_selected(self: &CanvasEngine, id: u64) -> bool;
        fn selection_picture(self: &CanvasEngine, scale: f64) -> SelectionPicture;
        fn contents(self: &CanvasEngine) -> Vec<ContentsRow>;
        /// The straightedge in item coordinates; a `length` of 0 puts it away.
        fn set_ruler(
            self: &mut CanvasEngine,
            x: f64,
            y: f64,
            degrees: f64,
            length: f64,
            width: f64,
        );

        /// How far the recording of this page is; `recording` 0 when there is none.
        fn set_recording_time(self: &mut CanvasEngine, recording: u64, ms: u32);
        /// A text box is being started: it belongs to what is said now.
        fn begin_typing(self: &mut CanvasEngine);
        /// Shows the page as it was then, or as it is with `recording` 0.
        fn set_replay(self: &mut CanvasEngine, recording: u64, ms: u32);
        /// Scrolls to what was being written, if it is out of sight.
        fn follow_replay(self: &mut CanvasEngine) -> bool;
        fn moment_at(self: &CanvasEngine, x: f64, y: f64) -> WrittenAt;

        /// `tool`: 0 = pen, 1 = highlighter, 2 = eraser, 3 = lasso, 4 = hand, 5 = space.
        fn set_tool(self: &mut CanvasEngine, tool: u8);
        fn tool(self: &CanvasEngine) -> u8;
        fn set_eraser_whole_strokes(self: &mut CanvasEngine, on: bool);
        fn set_eraser_size(self: &mut CanvasEngine, radius: f64);
        fn set_pen_pattern(self: &mut CanvasEngine, name: &str);
        fn set_highlighter(self: &mut CanvasEngine, r: f32, g: f32, b: f32, width: f64);
        fn hold(self: &mut CanvasEngine) -> String;
        fn selection_count(self: &CanvasEngine) -> usize;
        fn text_rows(self: &CanvasEngine) -> Vec<TextRow>;
        fn has_selection_drag(self: &CanvasEngine) -> bool;
        fn focus_rect(self: &mut CanvasEngine, x: f64, y: f64, w: f64, h: f64);
        fn focus_sheet(self: &mut CanvasEngine, index: usize);
        /// Whether the PDF has a link there on the screen.
        fn pdf_link_at(self: &CanvasEngine, x: f64, y: f64) -> bool;
        /// Scrolls to where it leads, or returns the web address it has.
        fn follow_pdf_link(self: &mut CanvasEngine, x: f64, y: f64) -> String;
        /// `go_back` returns to the view as it is now.
        fn remember_view(self: &mut CanvasEngine);
        /// The sheet `go_back` returns to, or -1.
        fn sheet_before(self: &CanvasEngine) -> i32;
        fn go_back(self: &mut CanvasEngine);
        fn forget_views(self: &mut CanvasEngine);
        /// Selecting the PDF's text, from places on the screen; false away from any text.
        fn begin_text_selection(self: &mut CanvasEngine, x: f64, y: f64) -> bool;
        fn extend_text_selection(self: &mut CanvasEngine, x: f64, y: f64);
        fn grab_text_selection(self: &mut CanvasEngine, first: bool);
        fn select_word(self: &mut CanvasEngine, x: f64, y: f64) -> bool;
        fn select_sheet_text(self: &mut CanvasEngine);
        fn clear_text_selection(self: &mut CanvasEngine);
        fn selected_text(self: &CanvasEngine) -> String;
        /// The first and the last selected line on the screen: x, y, width and height each.
        fn text_selection_ends(self: &CanvasEngine) -> Vec<f64>;
        fn highlight_selected_text(self: &mut CanvasEngine, r: f32, g: f32, b: f32);
        fn bookmarks(self: &CanvasEngine) -> Vec<BookmarkRow>;
        /// Marks a sheet or takes its mark away; -1 is the place in view. Returns the new
        /// bookmark's index, or -1.
        fn toggle_bookmark(self: &mut CanvasEngine, sheet: i32) -> i32;
        fn rename_bookmark(self: &mut CanvasEngine, index: usize, title: &str);
        fn remove_bookmark(self: &mut CanvasEngine, index: usize);
        fn focus_bookmark(self: &mut CanvasEngine, index: usize);
        fn clear_mark(self: &mut CanvasEngine);
        fn begin_math(
            self: &mut CanvasEngine,
            x: f64,
            y: f64,
            syntax: &str,
            r: f32,
            g: f32,
            b: f32,
        );
        fn edit_math(self: &mut CanvasEngine, id: u64) -> Vec<String>;
        fn set_math_draft(self: &mut CanvasEngine, source: &str, syntax: &str) -> String;
        fn commit_math(self: &mut CanvasEngine) -> bool;
        fn cancel_math(self: &mut CanvasEngine);
        fn math_at(self: &CanvasEngine, x: f64, y: f64) -> u64;
        fn math_draft_rect(self: &CanvasEngine) -> Vec<f64>;
        fn add_text(
            self: &mut CanvasEngine,
            x: f64,
            y: f64,
            width: f64,
            height: f64,
            markdown: &str,
        ) -> u64;
        fn set_text(self: &mut CanvasEngine, id: u64, markdown: &str, height: f64) -> bool;
        /// Links on this page, which was at `before` and is at `page`, follow what moved.
        fn follow_move(
            self: &mut CanvasEngine,
            before: &str,
            page: &str,
            from: &str,
            to: &str,
        ) -> bool;
        fn set_text_height(self: &mut CanvasEngine, id: u64, height: f64);
        fn text_at(self: &CanvasEngine, x: f64, y: f64) -> u64;
        fn to_doc(self: &CanvasEngine, x: f64, y: f64) -> Vec<f64>;
        fn texts_of_page(self: &CanvasEngine) -> Vec<TextRow>;
        fn selection_has_ink(self: &CanvasEngine) -> bool;
        fn selection_flips(self: &CanvasEngine) -> bool;
        fn selection_rect(self: &CanvasEngine) -> Vec<f64>;
        fn clear_selection(self: &mut CanvasEngine);
        fn select_all(self: &mut CanvasEngine);
        fn selected_ink_ids(self: &CanvasEngine) -> String;
        fn selection_jobs(self: &CanvasEngine, math: bool) -> Vec<LineJob>;
        fn replace_ink(
            self: &mut CanvasEngine,
            content: &str,
            math: bool,
            strokes: &str,
        ) -> Vec<f64>;
        fn delete_selection(self: &mut CanvasEngine);
        fn copy_selection(self: &mut CanvasEngine);
        fn cut_selection(self: &mut CanvasEngine);
        fn paste(self: &mut CanvasEngine);
        fn can_paste(self: &CanvasEngine) -> bool;
        fn insert_picture(self: &mut CanvasEngine, png: &[u8], x: f64, y: f64) -> bool;
        /// Renders the first pages of a PDF on a worker thread; `take_printout` places them.
        fn start_printout(self: &mut CanvasEngine, pdf: &[u8]);
        fn printout_busy(self: &CanvasEngine) -> bool;
        fn cancel_printout(self: &mut CanvasEngine);
        fn take_printout(self: &mut CanvasEngine, x: f64, y: f64) -> PrintoutState;
        fn recolor_selection(self: &mut CanvasEngine, r: f32, g: f32, b: f32, a: f32);
        /// Mirrors the selection across its center; `horizontal` mirrors left and right.
        fn flip_selection(self: &mut CanvasEngine, horizontal: bool);
        /// Turns the selection by quarter turns; positive turns clockwise.
        fn rotate_selection(self: &mut CanvasEngine, quarter_turns: i32);
        /// Moves the selection up or down within its categories:
        /// 0 bring to front, 1 bring forward, 2 send backward, 3 send to back.
        fn reorder_selection(self: &mut CanvasEngine, mode: u8);
        fn set_pen_color(self: &mut CanvasEngine, r: f32, g: f32, b: f32, a: f32);
        fn set_pen_width(self: &mut CanvasEngine, width: f64);
        fn pen_width(self: &CanvasEngine) -> f64;
        fn set_finger_draws(self: &mut CanvasEngine, on: bool);
        fn finger_draws(self: &CanvasEngine) -> bool;

        fn undo(self: &mut CanvasEngine);
        fn redo(self: &mut CanvasEngine);
        fn clear(self: &mut CanvasEngine) -> bool;
        fn unload(self: &mut CanvasEngine);
        fn can_undo(self: &CanvasEngine) -> bool;
        fn can_redo(self: &CanvasEngine) -> bool;
        fn revision(self: &CanvasEngine) -> u64;

        fn page_kind(self: &CanvasEngine) -> String;
        fn page_landscape(self: &CanvasEngine) -> bool;
        fn page_pattern(self: &CanvasEngine) -> String;
        fn set_page_style(self: &mut CanvasEngine, kind: &str, landscape: bool, pattern: &str);
        /// 0 narrow, 1 normal, 2 wide lines, grid or dots.
        fn page_spacing(self: &CanvasEngine) -> u8;
        fn set_page_spacing(self: &mut CanvasEngine, level: u8);
        fn set_desk_color(self: &mut CanvasEngine, r: f32, g: f32, b: f32);
        fn set_dark_pages(self: &mut CanvasEngine, on: bool);
        /// 0xRRGGBB as dark pages show it.
        fn dark_page_color(rgb: u32) -> u32;
        fn set_pressure_gamma(self: &mut CanvasEngine, gamma: f64);
        fn set_pressure_ignored(self: &mut CanvasEngine, on: bool);
        /// 0 = off … 3 = strong.
        fn set_smoothing_level(self: &mut CanvasEngine, level: u8);
    }

    unsafe extern "C++" {
        include!("ductus-qt/cpp/app.h");

        /// `program` is argv[0]: Qt for Android finds its plugins next to it. `files` are opened.
        fn run_app(program: &str, files: Vec<String>) -> i32;
    }
}

pub use crate::convert::{ConvertHandle, open_converter};
pub use crate::engine::{CanvasEngine, dark_page_color, new_canvas_engine};
pub use crate::import::{ImportHandle, can_import, open_importer};
pub use crate::library::{
    LibraryHandle, PrintJob, is_page, merge_pdf_files, open_library, pdf_page_count,
    pdf_support_problem, pdf_text, relocate_library,
};
pub use crate::models::{
    ModelsHandle, languages, locale_language, model_rows, open_models, remove_model, text_models,
};
pub use crate::recognize::{RecognitionHandle, open_recognizer};
pub use crate::search::{SearchHandle, open_search};
pub use crate::sound::{
    PlayerHandle, RecorderHandle, create_recorder, finish_recorder, open_player,
};
pub use crate::update::{UpdateHandle, open_updater, update_is_newer};
pub use ductus_hwr::set_processor_share;
