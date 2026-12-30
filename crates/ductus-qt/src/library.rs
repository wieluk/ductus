use crate::engine::CanvasEngine;
use crate::ffi::qobject::{
    ImportResult, LinkTarget, PlaceRow, SavedPage, TextPage, TrashRow, TreeRow,
};
use crate::import::ImportHandle;
use crate::recognize::RecognitionHandle;
use crate::saver::Saver;
use crate::worker::lock;
use ductus_canvas::Canvas;
use ductus_core::{
    Document, Item, PageKind, PageSettings, Png, Rgba, Stroke, release_freed_memory, stack_sheets,
};
use ductus_format::browse::moved;
use ductus_format::library::{pdf_stem, split};
use ductus_format::links::{self, Link};
use ductus_format::{Error, Filter, Library, Node, NodeKind, PageFile, RecognizedLine};
use ductus_pdf::{Additions, PdfFile, PdfPainter};
use kurbo::Rect;
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

fn fingerprint(bytes: &[u8]) -> u64 {
    use std::hash::{DefaultHasher, Hasher};
    let mut hash = DefaultHasher::new();
    hash.write(bytes);
    hash.finish()
}

/// When a file was written and its size: the same means the same content, without reading it.
type Stamp = Option<(SystemTime, u64)>;

fn stamp(path: &Path) -> Stamp {
    let meta = std::fs::metadata(path).ok()?;
    Some((meta.modified().ok()?, meta.len()))
}

struct Seen {
    fingerprint: u64,
    stamp: Stamp,
}

/// The version of an open page's file that we last read or wrote.
#[derive(Clone)]
struct DiskVersion(Arc<Mutex<Seen>>);

impl DiskVersion {
    /// Reads the file and remembers it.
    fn read(path: &Path) -> std::io::Result<(Vec<u8>, Self)> {
        // Taken first: a write in between then looks like a change, never like ours.
        let stamp = stamp(path);
        let bytes = std::fs::read(path)?;
        let seen = Seen {
            fingerprint: fingerprint(&bytes),
            stamp,
        };
        Ok((bytes, Self(Arc::new(Mutex::new(seen)))))
    }

    fn matches(&self, bytes: &[u8]) -> bool {
        lock(&self.0).fingerprint == fingerprint(bytes)
    }

    /// The file holds something else now. One that is gone has nothing to read.
    fn changed(&self, path: &Path) -> bool {
        let now = stamp(path);
        if now.is_none() || now == lock(&self.0).stamp {
            return false;
        }
        let Ok(bytes) = std::fs::read(path) else {
            return false;
        };
        if !self.matches(&bytes) {
            return true;
        }
        lock(&self.0).stamp = now;
        false
    }

    fn wrote(&self, path: &Path, bytes: &[u8]) {
        *lock(&self.0) = Seen {
            fingerprint: fingerprint(bytes),
            stamp: stamp(path),
        };
    }

    /// Runs on the saving thread, after the writes queued before. What another program wrote
    /// meanwhile becomes a conflict copy. Not `edited`: there's nothing worth replacing it for.
    fn write(
        &self,
        save: &ductus_format::library::PendingSave,
        bytes: &[u8],
        edited: bool,
        conflict: &AtomicBool,
    ) -> Result<()> {
        match std::fs::read(save.path()) {
            Ok(current) if self.matches(&current) => {}
            Ok(_) if !edited => return Ok(()),
            Ok(current) => {
                save.preserve_conflict(&current)?;
                conflict.store(true, Ordering::Release);
            }
            // Deleted elsewhere: the user's changes bring it back, read handwriting doesn't.
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                if !edited {
                    return Ok(());
                }
            }
            Err(e) => return Err(e.into()),
        }
        save.write(bytes)?;
        self.wrote(save.path(), bytes);
        Ok(())
    }
}

enum OpenKind {
    Svg {
        id: String,
        pdf: Option<String>,
    },
    /// `plain` is the file as it was opened, without what Ductus wrote.
    Pdf {
        plain: Arc<[u8]>,
    },
}

fn place(r: Rect) -> (f64, f64, f64, f64) {
    (r.x0, r.y0, r.width(), r.height())
}

fn point_count(strokes: &[Stroke], indices: &[usize]) -> usize {
    indices.iter().map(|&i| strokes[i].points.len()).sum()
}

/// The pictures the page shows; missing ones stay blank.
fn pictures_of(canvas: &Canvas, doc: &Document) -> BTreeMap<String, Png> {
    let names = doc.images().iter().map(|i| &i.source);
    names
        .filter_map(|name| Some((name.clone(), canvas.picture_bytes(name)?)))
        .collect()
}

fn rects(areas: &[ductus_core::SheetRect]) -> Vec<Rect> {
    let rect = |&(x, y, w, h): &_| Rect::new(x, y, x + w, y + h);
    areas.iter().map(rect).collect()
}

/// The bytes of a PDF written on directly, with everything on `doc`.
fn write_pdf(
    pdf: &[u8],
    doc: &Document,
    readings: &Readings,
    picture: &dyn Fn(&str) -> Option<Png>,
    text_layer: &[u8],
) -> Result<Vec<u8>> {
    let sheets = stack_sheets(doc.pdf_sheets());
    let additions = Additions {
        ink: &ductus_pdf::ink_by_page(doc),
        objects: &ductus_pdf::objects_by_page(doc, picture),
        lines: &readings.for_pdf(doc),
        bookmarks: &ductus_pdf::bookmarks_by_page(doc, &sheets),
        text_layer,
    };
    ductus_pdf::write_annotations(pdf, &additions).map_err(pdf_error)
}

mod readings;
mod sheets;
use readings::Readings;
use sheets::{NextSheets, SheetHistory};

struct OpenPage {
    disk: DiskVersion,
    path: String,
    kind: OpenKind,
    readings: Readings,
    sheets: SheetHistory,
}

impl OpenPage {
    /// It is a PDF, or written over one.
    fn has_pdf(&self) -> bool {
        !matches!(self.kind, OpenKind::Svg { pdf: None, .. })
    }
}

struct TreeView<'a> {
    filter: Filter,
    expanded: &'a HashSet<&'a str>,
    pinned: &'a HashSet<String>,
    keep: &'a str,
    /// Inside a notebook, folders that are notebooks themselves are listed on their own.
    sections_only: bool,
}

/// A page just read, for the canvas; the PDF is drawn below it.
type Loaded = (OpenPage, Document, Option<Rc<PdfFile>>);

/// Recent pages shown above the notebooks.
const RECENT_SHOWN: usize = 5;

pub struct LibraryHandle {
    /// Through `lib()`, which waits for pending saves, unless nothing written can matter.
    library: Library,
    saver: Saver,
    conflict: Arc<AtomicBool>,
    open: Option<OpenPage>,
    /// The page in the other half of a side-by-side view; `swap_open` makes it the open one.
    parked: Option<OpenPage>,
    /// The open page while `open_aside` has another in its place.
    aside: Option<OpenPage>,
    /// For the page about to be loaded again after its sheets changed.
    next_sheets: Option<NextSheets>,
}

type Result<T> = std::result::Result<T, Error>;

fn pdf_error(e: ductus_pdf::Error) -> Error {
    Error::Invalid(e.to_string())
}

pub fn open_library(root: &str, data_dir: &str) -> Result<Box<LibraryHandle>> {
    Ok(Box::new(LibraryHandle {
        library: Library::open(root, Path::new(data_dir))?,
        saver: Saver::new(),
        conflict: Arc::default(),
        open: None,
        parked: None,
        aside: None,
        next_sheets: None,
    }))
}

pub fn relocate_library(from: &str, to: &str, data_dir: &str) -> Result<()> {
    ductus_format::relocate_library(Path::new(from), Path::new(to), Path::new(data_dir))
}

pub fn is_page(file: &str) -> bool {
    ductus_format::library::is_page(Path::new(file))
}

pub fn merge_pdf_files(files: Vec<String>, target: &str) -> Result<()> {
    let parts = files
        .iter()
        .map(std::fs::read)
        .collect::<std::io::Result<Vec<_>>>()?;
    let bytes = ductus_pdf::merge(&parts).map_err(pdf_error)?;
    ductus_format::library::write_atomic(Path::new(target), &bytes)
}

fn path_of(page: Option<&OpenPage>) -> String {
    page.map(|p| p.path.clone()).unwrap_or_default()
}

fn filter(flags: u8) -> Filter {
    Filter {
        pages: flags & 1 != 0,
        pdfs: flags & 2 != 0,
        other_files: flags & 4 != 0,
        hide_empty_folders: flags & 8 != 0,
    }
}

fn parent_of(rel: &str) -> &str {
    split(rel).0
}

/// A path as the interface shows it.
fn shown(folder: &str) -> String {
    folder.replace('/', " › ")
}

/// Where a notebook is on disk, down to its own folder when that is named differently.
fn notebook_location<'a>(folder: &'a str, name: &str) -> &'a str {
    match split(folder) {
        (parent, own) if own == name => parent,
        _ => folder,
    }
}

fn relative<'a>(path: &'a str, folder: &str) -> &'a str {
    if folder.is_empty() {
        return path;
    }
    match path.strip_prefix(folder) {
        Some("") => "",
        Some(rest) => rest.strip_prefix('/').unwrap_or(path),
        None => path,
    }
}

fn is_pdf_path(rel: &str) -> bool {
    pdf_stem(split(rel).1).is_some()
}

fn open_pdf(bytes: Vec<u8>) -> Result<Rc<PdfFile>> {
    Ok(Rc::new(PdfFile::open(bytes).map_err(pdf_error)?))
}

/// A new page's paper: the open page's, unless a PDF sets that.
fn new_page_like(open: &CanvasEngine) -> PageSettings {
    let settings = *open.canvas().page_settings();
    if settings.kind == PageKind::Pdf {
        return PageSettings::default();
    }
    settings
}

impl LibraryHandle {
    pub fn root(&self) -> String {
        self.library.root().to_string_lossy().into_owned()
    }

    pub fn data_dir(&self) -> String {
        self.library.data_dir().to_string_lossy().into_owned()
    }

    pub fn is_empty(&self) -> Result<bool> {
        Ok(self.library.list("")?.is_empty())
    }

    pub fn rows(
        &self,
        expanded: &str,
        flags: u8,
        notebooks: bool,
        focus: &str,
        keep: &str,
    ) -> Result<Vec<TreeRow>> {
        let expanded: HashSet<&str> = expanded.lines().collect();
        let filter = filter(flags);
        let pinned: HashSet<String> = self.library.favorites().into_iter().collect();
        let mut out = Vec::new();
        let mut view = TreeView {
            filter,
            expanded: &expanded,
            pinned: &pinned,
            keep,
            sections_only: notebooks,
        };
        if !notebooks {
            let color = self.inherited_color(focus);
            self.tree_rows(focus, 0, color, &view, &mut out);
            return Ok(out);
        }
        // Narrowed to one notebook: its sections and pages, then notebooks kept inside it.
        let single = !focus.is_empty();
        if single {
            let color = self.inherited_color(focus);
            self.notebook_rows(focus, 0, color, &view, &mut out);
        } else {
            let favorites = self.library.favorites().into_iter();
            let recent = self.library.recent().into_iter().take(RECENT_SHOWN);
            let recent = recent.map(|p| ("recent", p));
            for (section, path) in favorites.map(|p| ("favorites", p)).chain(recent) {
                if let Some(node) = self.node(&path) {
                    let mut row = self.row(&node, 0, self.inherited_color(&path), &pinned);
                    row.quick = true;
                    row.section = section.into();
                    row.subtitle = self.place(&path);
                    out.push(row);
                }
            }
        }
        view.keep = "";
        for folder in self.library.notebooks(focus) {
            if folder == focus {
                continue;
            }
            let Some(node) = self.node(&folder) else {
                continue;
            };
            let color = self.inherited_color(&folder);
            let mut row = self.row(&node, 0, color, &pinned);
            row.section = "notebooks".into();
            row.is_notebook = true;
            if let Some(name) = self.library.notebook_name(&folder) {
                row.name = name;
            }
            row.subtitle = shown(relative(notebook_location(&folder, &row.name), focus));
            row.has_children = true;
            row.expanded = expanded.contains(folder.as_str());
            let open = row.expanded;
            out.push(row);
            if open {
                self.notebook_rows(&folder, 1, color, &view, &mut out);
            }
        }
        // One notebook needs no headings.
        if single {
            for row in &mut out {
                row.section.clear();
            }
        }
        Ok(out)
    }

    /// A notebook's sections and pages, then rows that add to it.
    fn notebook_rows(
        &self,
        notebook: &str,
        depth: u32,
        color: Option<Rgba>,
        view: &TreeView,
        out: &mut Vec<TreeRow>,
    ) {
        self.tree_rows(notebook, depth, color, view, out);
        for adder in ["page", "section"] {
            out.push(TreeRow {
                depth,
                path: notebook.to_owned(),
                section: "notebooks".into(),
                placeholder: adder.into(),
                ..TreeRow::default()
            });
        }
    }

    fn tree_rows(
        &self,
        folder: &str,
        depth: u32,
        inherited: Option<Rgba>,
        view: &TreeView,
        out: &mut Vec<TreeRow>,
    ) {
        let Ok(nodes) = self.library.list(folder) else {
            return;
        };
        for node in nodes.iter() {
            if !self.library.is_shown(node, view.filter)
                && moved(view.keep, &node.path, "").is_none()
            {
                continue;
            }
            if view.sections_only
                && node.kind == NodeKind::Folder
                && self.library.is_notebook(&node.path)
            {
                continue;
            }
            let color = match node.kind {
                NodeKind::Folder => self.library.folder_color(&node.path).or(inherited),
                _ => inherited,
            };
            let mut row = self.row(node, depth, color, view.pinned);
            if view.sections_only {
                row.section = "notebooks".into();
            }
            if node.kind == NodeKind::Folder {
                row.has_children = self.library.has_visible(&node.path, view.filter);
                row.expanded = view.expanded.contains(node.path.as_str());
                if let Some(name) = self.library.notebook_name(&node.path) {
                    row.is_notebook = true;
                    row.notebook_name = name;
                } else if view.sections_only {
                    row.kind = if self.holds_sections(&node.path, view.filter) {
                        "group"
                    } else {
                        "section"
                    }
                    .into();
                }
            }
            let open = row.expanded;
            out.push(row);
            if open && depth < 64 {
                self.tree_rows(&node.path, depth + 1, color, view, out);
            }
        }
    }

    fn holds_sections(&self, folder: &str, filter: Filter) -> bool {
        self.library.list(folder).is_ok_and(|nodes| {
            nodes.iter().any(|n| {
                n.kind == NodeKind::Folder
                    && self.library.is_shown(n, filter)
                    && !self.library.is_notebook(&n.path)
            })
        })
    }

    fn row(
        &self,
        node: &Node,
        depth: u32,
        color: Option<Rgba>,
        pinned: &HashSet<String>,
    ) -> TreeRow {
        TreeRow {
            depth,
            is_folder: node.kind == NodeKind::Folder,
            is_pdf: node.kind == NodeKind::Pdf,
            is_file: node.kind == NodeKind::File,
            name: node.name.clone(),
            path: node.path.clone(),
            color: color.map(Rgba::to_hex).unwrap_or_default(),
            conflict: node.conflict,
            pinned: pinned.contains(&node.path),
            ..TreeRow::default()
        }
    }

    fn node(&self, rel: &str) -> Option<Node> {
        let nodes = self.library.list(parent_of(rel)).ok()?;
        nodes.iter().find(|n| n.path == rel).cloned()
    }

    fn inherited_color(&self, rel: &str) -> Option<Rgba> {
        let mut folder = rel;
        while !folder.is_empty() {
            if let Some(c) = self.library.folder_color(folder) {
                return Some(c);
            }
            folder = parent_of(folder);
        }
        None
    }

    pub fn set_pinned(&self, path: &str, pinned: bool) -> Result<()> {
        self.library.set_pinned(path, pinned)
    }

    pub fn move_notebook(&self, path: &str, delta: i32, focus: &str) -> Result<()> {
        self.library.move_notebook(path, delta, focus)
    }

    pub fn set_notebook(&self, folder: &str, name: &str) -> Result<()> {
        let name = name.trim();
        self.library
            .set_notebook(folder, (!name.is_empty()).then_some(name))
    }

    pub fn notebook_name(&self, folder: &str) -> String {
        self.library.notebook_name(folder).unwrap_or_default()
    }

    pub fn notebook_of(&self, path: &str) -> String {
        self.library.notebook_of(path).unwrap_or_default()
    }

    pub fn add_recent(&self, page: &str) -> Result<()> {
        self.library.add_recent(page)
    }

    pub fn clear_recent(&self) -> Result<()> {
        self.library.clear_recent()
    }

    pub fn page_targets(&self) -> Vec<PlaceRow> {
        let mut targets = Vec::new();
        for notebook in self.notebook_list() {
            let at = targets.len();
            targets.push(notebook);
            self.section_targets(at, &mut targets);
        }
        targets
    }

    /// Adds the sections in the target at `parent`.
    fn section_targets(&self, parent: usize, targets: &mut Vec<PlaceRow>) {
        for section in self.subfolders(&targets[parent].path.clone()) {
            if !self.library.is_notebook(&section.path) {
                let name = format!("{} › {}", targets[parent].name, section.name);
                let at = targets.len();
                targets.push(PlaceRow { name, ..section });
                self.section_targets(at, targets);
            }
        }
    }

    pub fn notebook_list(&self) -> Vec<PlaceRow> {
        let notebooks = self.library.notebooks("").into_iter();
        notebooks
            .map(|path| PlaceRow {
                name: self.notebook_name(&path),
                path,
                notebook: String::new(),
            })
            .collect()
    }

    pub fn subfolders(&self, folder: &str) -> Vec<PlaceRow> {
        let nodes = self.library.visible(folder, Filter::default()).into_iter();
        nodes
            .filter(|node| node.kind == NodeKind::Folder)
            .map(|node| PlaceRow {
                notebook: self.notebook_name(&node.path),
                name: node.name,
                path: node.path,
            })
            .collect()
    }

    /// Where a shortcut leads: the notebook's folders, then the notebook and section, which eliding keeps.
    fn place(&self, path: &str) -> String {
        let parent = parent_of(path);
        match self.library.notebook_of(path) {
            Some(notebook) if notebook != path => {
                let name = self.notebook_name(&notebook);
                let inside = match relative(parent, &notebook) {
                    "" => name.clone(),
                    section => format!("{name} › {}", shown(section)),
                };
                match notebook_location(&notebook, &name) {
                    "" => inside,
                    location => format!("{} · {inside}", shown(location)),
                }
            }
            _ => shown(parent),
        }
    }

    pub fn absolute_path(&self, path: &str) -> String {
        self.library.abs(path).to_string_lossy().into_owned()
    }

    pub fn import_page(&self, parent: &str, file: &str) -> Result<String> {
        self.lib().import_page(parent, Path::new(file))
    }

    pub fn unique_name(&self, parent: &str, base: &str) -> String {
        self.lib().unique_name(parent, base)
    }

    pub fn create_folder(&self, parent: &str, name: &str) -> Result<String> {
        self.lib().create_folder(parent, name)
    }

    pub fn create_page(&mut self, parent: &str, name: &str, like: &CanvasEngine) -> Result<String> {
        self.lib_mut()
            .create_page(parent, name, new_page_like(like))
    }

    pub fn create_page_styled(
        &mut self,
        parent: &str,
        name: &str,
        like: &CanvasEngine,
        kind: &str,
        landscape: bool,
        pattern: &str,
    ) -> Result<String> {
        let settings = crate::engine::styled(new_page_like(like), kind, landscape, pattern);
        self.lib_mut().create_page(parent, name, settings)
    }

    pub fn rename(&mut self, path: &str, name: &str) -> Result<String> {
        let new = self.lib().rename(path, name)?;
        self.follow_move(path, &new);
        Ok(new)
    }

    pub fn move_to(&mut self, path: &str, parent: &str, index: i32) -> Result<String> {
        let index = usize::try_from(index).ok();
        let new = self.lib().move_to(path, parent, index)?;
        self.follow_move(path, &new);
        Ok(new)
    }

    fn follow_move(&mut self, from: &str, to: &str) {
        for page in [&mut self.open, &mut self.parked].into_iter().flatten() {
            if let Some(updated) = moved(&page.path, from, to) {
                page.path = updated;
            }
        }
    }

    /// Loads a page that isn't open, to change and save it; `close_aside` ends that.
    pub fn open_aside(&mut self, path: &str, canvas: &mut CanvasEngine) -> Result<()> {
        self.aside = self.open.take();
        self.load_into(path, canvas)
            .inspect_err(|_| self.close_aside())
    }

    pub fn close_aside(&mut self) {
        self.open = self.aside.take();
    }

    pub fn link_url(&self, page: &str, target: &str, sheet: i32) -> String {
        links::url(page, target, usize::try_from(sheet).ok())
    }

    pub fn link_target(&self, page: &str, url: &str) -> LinkTarget {
        match links::resolve(page, url) {
            None => LinkTarget::default(),
            Some(Link::Web(url)) => LinkTarget {
                kind: "web".into(),
                path: url,
                ..LinkTarget::default()
            },
            Some(Link::Page { path, sheet }) => {
                let exists = self.library.exists(&path);
                LinkTarget {
                    kind: if exists { "page" } else { "missing" }.into(),
                    trash_id: if exists {
                        String::new()
                    } else {
                        self.in_trash(&path)
                    },
                    sheet: sheet.map_or(-1, |s| s as i32),
                    path,
                }
            }
        }
    }

    /// The trash id of what was last deleted at `path`, or "".
    fn in_trash(&self, path: &str) -> String {
        // The trash remembers PDFs without their extension too.
        let (original, kind) = match pdf_stem(path) {
            Some(stem) => (stem, NodeKind::Pdf),
            None => (path, NodeKind::Page),
        };
        let trash = self.lib().trash().unwrap_or_default();
        let deleted = trash
            .into_iter()
            .find(|e| e.kind == kind && e.original == original);
        deleted.map(|e| e.id).unwrap_or_default()
    }

    /// The links in a text box on `page` whose page is gone.
    pub fn missing_links(&self, page: &str, markdown: &str) -> Vec<String> {
        links::urls(markdown)
            .into_iter()
            .filter(|url| match links::resolve(page, url) {
                Some(Link::Page { path, .. }) => !self.library.exists(&path),
                _ => false,
            })
            .collect()
    }

    pub fn remove(&mut self, path: &str) -> Result<String> {
        let id = self.lib().delete(path)?;
        for page in [&mut self.open, &mut self.parked] {
            page.take_if(|p| moved(&p.path, path, "").is_some());
        }
        Ok(id)
    }

    pub fn swap_open(&mut self) {
        std::mem::swap(&mut self.open, &mut self.parked);
    }

    pub fn parked_page(&self) -> String {
        path_of(self.parked.as_ref())
    }

    pub fn pages_in(&self, folder: &str) -> Result<Vec<String>> {
        self.lib().pages_in(folder)
    }

    pub fn trash_rows(&self) -> Result<Vec<TrashRow>> {
        let trash = self.lib().trash()?.into_iter();
        let row = |entry: ductus_format::library::TrashEntry| {
            let (parent, name) = split(&entry.original);
            TrashRow {
                name: name.to_owned(),
                location: shown(parent),
                kind: match entry.kind {
                    NodeKind::Page => "page",
                    NodeKind::Pdf => "pdf",
                    NodeKind::Folder => "folder",
                    NodeKind::File => "file",
                }
                .into(),
                deleted: entry.deleted,
                id: entry.id,
            }
        };
        Ok(trash.map(row).collect())
    }

    pub fn restore(&mut self, id: &str) -> Result<String> {
        self.lib().restore(id)
    }

    pub fn purge(&self, id: &str) -> Result<()> {
        self.lib().purge(id)
    }

    pub fn empty_trash(&self) -> Result<()> {
        self.lib().empty_trash()
    }

    pub fn versions(&self, path: &str) -> Result<Vec<u64>> {
        Ok(self
            .lib()
            .versions(path)?
            .into_iter()
            .map(|v| v.saved)
            .collect())
    }

    pub fn restore_version(&mut self, path: &str, saved: u64) -> Result<()> {
        self.lib_mut().restore_version(path, saved)
    }

    /// What `path` is a sync tool's conflict copy of, if that is still there.
    pub fn conflict_original(&self, path: &str) -> String {
        let (folder, name) = split(path);
        let original = ductus_format::library::conflict_original(name).map(|name| match folder {
            "" => name,
            _ => format!("{folder}/{name}"),
        });
        original
            .filter(|o| self.library.exists(o))
            .unwrap_or_default()
    }

    /// The original gets the contents of its conflict copy.
    pub fn keep_conflict_copy(&mut self, original: &str, copy: &str) -> Result<()> {
        self.lib_mut().replace_with_conflict_copy(original, copy)
    }

    /// Adds to the open page what `copy` has and it lacks; gives how many items that were.
    pub fn combine_with(&self, copy: &str, canvas: &mut CanvasEngine) -> Result<usize> {
        self.saver.wait_for(copy);
        let canvas = canvas.canvas_mut();
        let (_, theirs, _) = if is_pdf_path(copy) {
            self.read_pdf(copy, canvas)?
        } else {
            self.read_page(copy, canvas)?
        };
        if theirs.pdf_sheets() != canvas.document().pdf_sheets() {
            return Err(Error::Invalid(
                "The two have different pages, so they can't be combined. Compare them side by side.".into(),
            ));
        }
        Ok(canvas.combine(&theirs))
    }

    pub fn copy_version(&self, path: &str, saved: u64, name: &str) -> Result<String> {
        self.lib().copy_version(path, saved, name)
    }

    pub fn set_color(&self, path: &str, color: &str) -> Result<()> {
        self.lib().set_color(path, Rgba::from_hex(color))
    }

    pub fn open_page(&self) -> String {
        path_of(self.open.as_ref())
    }

    pub fn page_file(&self, path: &str) -> String {
        self.library.file_of(path).to_string_lossy().into_owned()
    }

    pub(crate) fn lib(&self) -> &Library {
        self.saver.wait();
        &self.library
    }

    fn lib_mut(&mut self) -> &mut Library {
        self.saver.wait();
        &mut self.library
    }

    /// Saves finished since last asked.
    pub fn take_saved(&self) -> Vec<SavedPage> {
        self.saver
            .take_done()
            .into_iter()
            .map(|done| SavedPage {
                path: done.page,
                error: done.error,
                edited: done.edited,
            })
            .collect()
    }

    pub fn saving(&self) -> bool {
        self.saver.busy()
    }

    fn recording_folder(&self) -> PathBuf {
        Path::new(&self.data_dir()).join("recording")
    }

    pub fn begin_recording(&self, page: &str, id: u64) -> Result<String> {
        std::fs::create_dir_all(self.recording_folder())?;
        self.note_recording(page, id)?;
        let file = self.recording_folder().join(format!("{id}.ogg"));
        Ok(file.to_string_lossy().into_owned())
    }

    /// Beside the sound, for after a crash.
    pub fn note_recording(&self, page: &str, id: u64) -> Result<()> {
        let note = self.recording_folder().join(format!("{id}.txt"));
        Ok(std::fs::write(note, page)?)
    }

    pub fn keep_recording(&mut self, id: u64, name: &str, like: &CanvasEngine) -> Result<String> {
        let sound = self.recording_folder().join(format!("{id}.ogg"));
        let note = sound.with_extension("txt");
        let mut page = std::fs::read_to_string(&note).unwrap_or_default();
        match ductus_audio::Player::open(&sound, ductus_audio::RATE) {
            Ok(_) => {
                // The page was deleted meanwhile, maybe on another device: the sound gets its own.
                if page.is_empty() || !self.library.exists(&page) {
                    page = self.create_page("", &self.unique_name("", name), like)?;
                    // If the sound can't be moved there now, the next try finds this page.
                    self.note_recording(&page, id)?;
                }
                self.library.add_recording(&page, id, &sound)?;
            }
            // Not readable now, which says nothing about what is in it.
            Err(ductus_audio::Error::Io(e)) if e.kind() != std::io::ErrorKind::NotFound => {
                return Err(e.into());
            }
            Err(_) => {
                page.clear();
                let _ = std::fs::remove_file(&sound);
            }
        }
        let _ = std::fs::remove_file(&note);
        Ok(page)
    }

    pub fn unfinished_recordings(&self) -> Vec<u64> {
        let files = std::fs::read_dir(self.recording_folder());
        let files = files.into_iter().flatten().flatten().map(|f| f.path());
        let sound = files.filter(|f| f.extension().is_some_and(|e| e == "ogg"));
        let mut ids: Vec<u64> = sound
            .filter_map(|f| f.file_stem()?.to_str()?.parse().ok())
            .collect();
        ids.sort_unstable();
        ids
    }

    pub fn recordings(&self, page: &str) -> Vec<u64> {
        self.library.recordings(page)
    }

    pub fn recording_file(&self, page: &str, id: u64) -> String {
        let file = self.library.recording_file(page, id);
        file.to_string_lossy().into_owned()
    }

    pub fn remove_recording(&self, page: &str, id: u64) -> Result<()> {
        self.library.remove_recording(page, id)
    }

    pub fn wait_saved(&self) {
        self.saver.wait();
    }

    pub fn take_conflict(&self) -> bool {
        self.conflict.swap(false, Ordering::AcqRel)
    }

    pub fn changed_on_disk(&self, path: &str) -> bool {
        [&self.open, &self.parked]
            .into_iter()
            .flatten()
            .find(|p| p.path == path)
            .is_some_and(|p| p.disk.changed(Path::new(&self.page_file(path))))
    }

    pub fn load_into(&mut self, path: &str, canvas: &mut CanvasEngine) -> Result<()> {
        // Opening another page needn't wait for the one just left to be written.
        self.saver.wait_for(path);
        let next = self.next_sheets.take();
        let (mut open, doc, pdf) = if is_pdf_path(path) {
            self.read_pdf(path, canvas.canvas_mut())?
        } else {
            self.read_page(path, canvas.canvas_mut())?
        };
        let c = canvas.canvas_mut();
        c.set_sheet_painter(pdf.map(|file| Box::new(PdfPainter(file)) as _));
        match next {
            Some(next) => open.sheets = next.load(path, c, doc),
            None => c.load_document(doc),
        }
        self.open = Some(open);
        // Parsing the page and dropping the previous one freed a lot.
        release_freed_memory();
        Ok(())
    }

    /// A PDF written on directly. pdfium shows it without our ink and objects, which the canvas
    /// draws.
    fn read_pdf(&self, path: &str, canvas: &mut Canvas) -> Result<Loaded> {
        let (bytes, disk) = DiskVersion::read(&self.library.abs(path))?;
        let (saved, plain) = ductus_pdf::read_saved(bytes).map_err(pdf_error)?;
        let file = open_pdf(plain)?;
        let sizes = file.page_sizes();
        for object in &saved.objects {
            if let Item::Image(image) = &object.item {
                canvas.add_picture(&image.source, object.png.clone());
            }
        }
        let settings = PageSettings {
            kind: PageKind::Pdf,
            ..PageSettings::default()
        };
        let items = ductus_pdf::document_items(sizes, saved.ink, saved.objects);
        let mut doc = Document::with_timed_items(settings, items);
        doc.set_bookmarks(ductus_pdf::document_bookmarks(sizes, saved.bookmarks));
        doc.set_pdf_sheets(sizes.to_vec());
        let open = OpenPage {
            disk,
            path: path.to_owned(),
            kind: OpenKind::Pdf {
                plain: Arc::clone(file.bytes()),
            },
            readings: Readings::from_pdf(&doc, saved.lines),
            sheets: SheetHistory::default(),
        };
        Ok((open, doc, Some(file)))
    }

    fn read_page(&self, path: &str, canvas: &mut Canvas) -> Result<Loaded> {
        let (svg, disk) = DiskVersion::read(&self.library.page_file(path))?;
        let mut page = ductus_format::read_page(&String::from_utf8_lossy(&svg))?;
        let pdf = match &page.pdf {
            Some(name) => Some(open_pdf(self.library.read_page_pdf(path, name)?)?),
            None => None,
        };
        // The PDF is authoritative for its page sizes.
        if let Some(file) = &pdf {
            page.document.set_pdf_sheets(file.page_sizes().to_vec());
        }
        for (name, bytes) in page.pictures {
            canvas.add_picture(&name, bytes);
        }
        let open = OpenPage {
            disk,
            path: path.to_owned(),
            kind: OpenKind::Svg {
                id: page.id,
                pdf: page.pdf,
            },
            readings: Readings::from_page(page.document.strokes(), page.recognized),
            sheets: SheetHistory::default(),
        };
        Ok((open, page.document, pdf))
    }

    /// Takes what the page holds now and writes it on the saving thread (`take_saved` reports it).
    pub fn save_from(
        &mut self,
        canvas: &CanvasEngine,
        text_layer: &[u8],
        edited: bool,
    ) -> Result<()> {
        let Some(open) = &self.open else {
            return Ok(());
        };
        let document = canvas.canvas().committed_document();
        let pictures = pictures_of(canvas.canvas(), &document);
        let readings = open.readings.clone();
        let (disk, conflict) = (open.disk.clone(), Arc::clone(&self.conflict));
        match &open.kind {
            OpenKind::Svg { id, pdf } => {
                let save = self.library.prepare_page_save(&open.path, id);
                let mut page = PageFile {
                    id: id.clone(),
                    document,
                    pdf: pdf.clone(),
                    recognized: Vec::new(),
                    pictures,
                };
                self.saver.queue(&open.path, edited, move || {
                    page.recognized = readings.for_page(page.document.strokes());
                    let svg = ductus_format::write_page(&page);
                    disk.write(&save, svg.as_bytes(), edited, &conflict)
                });
            }
            OpenKind::Pdf { plain } => {
                let plain = Arc::clone(plain);
                let save = self.library.prepare_pdf_save(&open.path);
                let text_layer = text_layer.to_vec();
                self.saver.queue(&open.path, edited, move || {
                    let current = std::fs::read(save.path())
                        .ok()
                        .filter(|bytes| disk.matches(bytes));
                    // Deleted, or another device's: its pages needn't be those we wrote on.
                    let base = current.as_deref().unwrap_or(&plain);
                    let picture = |name: &str| pictures.get(name).cloned();
                    let updated = write_pdf(base, &document, &readings, &picture, &text_layer)?;
                    disk.write(&save, &updated, edited, &conflict)?;
                    // Rewriting the PDF parsed all of it.
                    drop((current, updated));
                    release_freed_memory();
                    Ok(())
                });
            }
        }
        Ok(())
    }

    /// Queues the open page's lines that haven't been read yet; returns how many were added.
    pub fn queue_recognition(
        &mut self,
        canvas: &CanvasEngine,
        recognizer: &RecognitionHandle,
        lang: &str,
    ) -> usize {
        let Some(open) = &mut self.open else {
            return 0;
        };
        let strokes = canvas.canvas().document().strokes();
        let mut added = 0;
        for line in ductus_hwr::find_lines(strokes) {
            if !open.readings.has(&line.key) {
                open.readings.ask(strokes, &line);
                added += usize::from(recognizer.submit(&open.path, &line, strokes, lang));
            }
        }
        added
    }

    #[allow(clippy::too_many_arguments)]
    pub fn apply_recognition(
        &mut self,
        page: &str,
        key: &str,
        text: &str,
        x: f64,
        y: f64,
        w: f64,
        h: f64,
        lang: &str,
    ) -> Result<bool> {
        let line = RecognizedLine {
            key: key.into(),
            text: text.into(),
            rect: (x, y, w, h),
            lang: (!lang.is_empty() && lang != "auto").then(|| lang.to_owned()),
            ink: Vec::new(),
        };
        if let Some(open) = self.open.as_mut().filter(|o| o.path == page) {
            open.readings.add(line);
            return Ok(true);
        }
        // The other half was saved when it was left, so its file below is current too.
        let mut disk = None;
        if let Some(parked) = self.parked.as_mut().filter(|p| p.path == page) {
            parked.readings.add(line.clone());
            disk = Some(parked.disk.clone());
        }
        // Read again when the PDF is opened: its text boxes need the canvas to be written.
        if is_pdf_path(page) {
            return Ok(false);
        }
        // Not open (any more): update the file if that ink is still there. A cache, so no history.
        let save = self.library.prepare_page_save_without_history(page);
        self.saver.queue(page, false, move || {
            let svg = std::fs::read_to_string(save.path())?;
            if disk.as_ref().is_some_and(|d| !d.matches(svg.as_bytes())) {
                return Ok(());
            }
            let mut file = ductus_format::read_page(&svg)?;
            let strokes = file.document.strokes();
            let current = ductus_hwr::find_lines(strokes);
            let Some(ink) = current.iter().find(|l| l.key == line.key) else {
                return Ok(());
            };
            let mut readings = Readings::from_page(strokes, file.recognized);
            readings.ask(strokes, ink);
            readings.add(line);
            file.recognized = readings.for_page(strokes);
            let updated = ductus_format::write_page(&file);
            if std::fs::read_to_string(save.path())? == svg {
                save.write(updated.as_bytes())?;
                if let Some(d) = disk {
                    d.wrote(save.path(), updated.as_bytes());
                }
            }
            Ok(())
        });
        Ok(false)
    }

    pub fn close_page(&mut self) {
        self.open = None;
    }

    pub fn finish_import(
        &mut self,
        importer: &ImportHandle,
        parent: &str,
        name: &str,
    ) -> Result<ImportResult> {
        let mut import = importer.take().map_err(Error::Invalid)?;
        let name = name.trim();
        if !name.is_empty() {
            match &mut import.entry {
                ductus_import::Entry::Page(page) => page.name = name.to_owned(),
                ductus_import::Entry::Folder { name: n, .. } => *n = name.to_owned(),
                ductus_import::Entry::File { .. } => {}
            }
        }
        let saved = ductus_import::save(self.lib_mut(), parent, &import)?;
        Ok(ImportResult {
            root: saved.root,
            page: saved.first_page.unwrap_or_default(),
            warnings: import.warnings.join("\n"),
        })
    }

    pub fn import_pdf(&mut self, parent: &str, file: &str, annotate: bool) -> Result<String> {
        let source = Path::new(file);
        let bytes = std::fs::read(source)?;
        let stem = source
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Imported PDF".into());
        let name = self.lib().unique_name(parent, &stem);
        // Make sure it opens before adding anything to the library.
        let sizes = open_pdf(bytes.clone())?.page_sizes().to_vec();
        if annotate {
            self.lib().add_pdf(parent, &name, &bytes)
        } else {
            self.lib_mut().create_pdf_page(parent, &name, &bytes, sizes)
        }
    }

    pub fn export_pdf(&self, target: &str, canvas: &CanvasEngine, overlay: &[u8]) -> Result<()> {
        let bytes = self.export_bytes(canvas, overlay)?;
        ductus_format::library::write_atomic(Path::new(target), &bytes)
    }

    pub fn export_areas(&self, canvas: &CanvasEngine) -> Vec<f64> {
        let areas = self.areas(canvas).into_iter();
        areas.flat_map(|(x, y, w, h)| [x, y, w, h]).collect()
    }

    /// The exported pages as they lie on the document.
    fn areas(&self, canvas: &CanvasEngine) -> Vec<ductus_core::SheetRect> {
        let doc = canvas.canvas().document();
        match &self.open {
            None => Vec::new(),
            Some(open) if open.has_pdf() => stack_sheets(doc.pdf_sheets()),
            Some(_) => ductus_pdf::page_areas(doc).into_iter().map(place).collect(),
        }
    }

    /// The pages to lay text boxes out on, for an export or for a PDF written on directly.
    pub fn text_pages(&self, canvas: &CanvasEngine, in_place: bool) -> Vec<TextPage> {
        let doc = canvas.canvas().document();
        let areas = self.areas(canvas);
        let pages = match in_place {
            true => ductus_pdf::text_pages_in_place(doc),
            false => ductus_pdf::text_pages_of_export(doc, &rects(&areas)),
        };
        let page = |p: ductus_pdf::TextPage| {
            let &(x, y, width, height) = areas.get(p.page)?;
            Some(TextPage {
                x,
                y,
                width,
                height,
                texts: p.texts.iter().map(|t| t.0).collect(),
            })
        };
        pages.into_iter().filter_map(page).collect()
    }

    pub fn print_job(&self, canvas: &CanvasEngine, overlay: &[u8]) -> Result<Box<PrintJob>> {
        let bytes = self.export_bytes(canvas, overlay)?;
        Ok(Box::new(PrintJob(PdfFile::open(bytes).map_err(pdf_error)?)))
    }

    fn export_bytes(&self, canvas: &CanvasEngine, overlay: &[u8]) -> Result<Vec<u8>> {
        let Some(open) = &self.open else {
            return Err(Error::Invalid("No page is open.".into()));
        };
        let inner = canvas.canvas();
        let doc = inner.document();
        let picture = |name: &str| ductus_pdf::PdfImage::from_png(&inner.picture_bytes(name)?);
        let areas = self.areas(canvas);
        let source = match &open.kind {
            OpenKind::Pdf { .. } => Some(self.lib().read_pdf(&open.path)?),
            OpenKind::Svg { pdf: None, .. } => None,
            OpenKind::Svg {
                pdf: Some(name), ..
            } => Some(self.lib().read_page_pdf(&open.path, name)?),
        };
        let bytes = || {
            let base = match source {
                None => ductus_pdf::paper_pages(doc)?,
                Some(source) => ductus_pdf::flatten(source)?,
            };
            let rects = rects(&areas);
            let mut bytes = ductus_pdf::add_layers(&base, doc, &rects, &picture, overlay)?;
            if !doc.bookmarks().is_empty() {
                let bookmarks = ductus_pdf::bookmarks_by_page(doc, &areas);
                bytes = ductus_pdf::add_bookmarks(&bytes, &bookmarks)?;
            }
            Ok(bytes)
        };
        bytes().map_err(pdf_error)
    }
}

pub struct PrintJob(PdfFile);

impl PrintJob {
    pub fn print_page_count(&self) -> usize {
        self.0.page_count()
    }

    pub fn print_page_aspect(&self, index: usize) -> f64 {
        let (w, h) = self.0.page_sizes()[index];
        w / h
    }

    pub fn print_page_pixels(&self, index: usize, width: u32, height: u32) -> Result<Vec<u8>> {
        let mut pixmap = tiny_skia::Pixmap::new(width.max(1), height.max(1))
            .ok_or_else(|| Error::Invalid("The page is too large to print.".into()))?;
        let (w, _) = self.0.page_sizes()[index];
        self.0
            .render_into(index, &mut pixmap, (0.0, 0.0), f64::from(width) / w)
            .map_err(pdf_error)?;
        Ok(pixmap.take())
    }
}

fn pdf_at(path: &str) -> Option<PdfFile> {
    PdfFile::open(std::fs::read(path).ok()?).ok()
}

/// 0 for a file that can't be read.
pub fn pdf_page_count(path: &str) -> usize {
    pdf_at(path).map_or(0, |file| file.page_count())
}

pub fn pdf_text(path: &str) -> String {
    let Some(file) = pdf_at(path) else {
        return String::new();
    };
    let texts = (0..file.page_count()).filter_map(|i| file.page_text(i).ok());
    texts.collect::<Vec<_>>().join("\n")
}

pub fn pdf_support_problem() -> String {
    ductus_pdf::pdfium_status().unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moved_paths_follow_renames() {
        assert_eq!(moved("A/B", "A/B", "A/C").as_deref(), Some("A/C"));
        assert_eq!(moved("A/B/p", "A/B", "X/B").as_deref(), Some("X/B/p"));
        assert_eq!(moved("A/Bee/p", "A/B", "X"), None);
    }

    fn library(dir: &Path) -> Box<LibraryHandle> {
        let path = |name: &str| dir.join(name).to_str().unwrap().to_owned();
        open_library(&path("Notes"), &path("app")).unwrap()
    }

    /// A library with one page, open in `canvas`.
    fn with_page(dir: &Path) -> (Box<LibraryHandle>, CanvasEngine, String) {
        let mut handle = library(dir);
        let mut canvas = *crate::engine::new_canvas_engine();
        let page = handle.create_page("", "Page", &canvas).unwrap();
        handle.load_into(&page, &mut canvas).unwrap();
        (handle, canvas, page)
    }

    fn saved(handle: &LibraryHandle) -> Vec<String> {
        handle.wait_saved();
        handle.take_saved().into_iter().map(|s| s.error).collect()
    }

    fn conflict_copies(dir: &Path) -> Vec<std::path::PathBuf> {
        std::fs::read_dir(dir.join("Notes"))
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.to_string_lossy().contains(".sync-conflict-"))
            .collect()
    }

    #[test]
    fn what_another_device_wrote_is_kept_beside_our_changes() {
        let dir = tempfile::tempdir().unwrap();
        let (mut handle, mut canvas, page) = with_page(dir.path());
        let file = handle.page_file(&page);
        let theirs = std::fs::read_to_string(&file).unwrap() + "<!-- theirs -->";
        assert!(!handle.changed_on_disk(&page));
        std::fs::write(&file, &theirs).unwrap();
        assert!(handle.changed_on_disk(&page));

        // Read handwriting alone replaces nothing.
        handle.save_from(&canvas, &[], false).unwrap();
        assert_eq!(saved(&handle), [""]);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), theirs);
        assert!(!handle.take_conflict());

        canvas.add_text(10.0, 10.0, 100.0, 20.0, "ours");
        handle.save_from(&canvas, &[], true).unwrap();
        assert_eq!(saved(&handle), [""]);
        assert!(std::fs::read_to_string(&file).unwrap().contains("ours"));
        assert!(handle.take_conflict());
        let copies = conflict_copies(dir.path());
        assert_eq!(copies.len(), 1);
        assert_eq!(std::fs::read_to_string(&copies[0]).unwrap(), theirs);

        // Our own writes are no conflict.
        assert!(!handle.changed_on_disk(&page));
        handle.save_from(&canvas, &[], true).unwrap();
        assert_eq!(saved(&handle), [""]);
        assert_eq!(conflict_copies(dir.path()).len(), 1);
    }

    #[test]
    fn conflict_copies_are_combined_or_take_over() {
        let dir = tempfile::tempdir().unwrap();
        let (mut handle, mut canvas, page) = with_page(dir.path());
        canvas.add_text(10.0, 10.0, 100.0, 20.0, "shared");
        handle.save_from(&canvas, &[], true).unwrap();
        assert_eq!(saved(&handle), [""]);
        let file = handle.page_file(&page);
        let copy = "Page.sync-conflict-20261113-101010-ABC";
        let theirs = std::fs::read_to_string(&file).unwrap();
        std::fs::write(handle.page_file(copy), theirs.replace("shared", "changed")).unwrap();
        assert_eq!(handle.conflict_original(copy), page);
        assert_eq!(handle.conflict_original(&page), "");
        assert_eq!(handle.conflict_original("Gone.sync-conflict-1"), "");

        let texts = |canvas: &CanvasEngine| -> Vec<(String, f64)> {
            let items = canvas.canvas().document().texts().iter();
            items.map(|t| (t.markdown.clone(), t.x)).collect()
        };
        assert_eq!(handle.combine_with(copy, &mut canvas).unwrap(), 1);
        assert_eq!(
            texts(&canvas),
            [("shared".into(), 10.0), ("changed".into(), 34.0)]
        );
        canvas.canvas_mut().undo();
        assert_eq!(texts(&canvas).len(), 1);
        std::fs::write(handle.page_file(copy), &theirs).unwrap();
        assert_eq!(handle.combine_with(copy, &mut canvas).unwrap(), 0);

        std::fs::write(handle.page_file(copy), theirs.replace("shared", "changed")).unwrap();
        handle.keep_conflict_copy(&page, copy).unwrap();
        assert!(std::fs::read_to_string(&file).unwrap().contains("changed"));
        let version = handle.versions(&page).unwrap()[0];
        handle.restore_version(&page, version).unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), theirs);
    }

    /// Writes a word of three letters.
    fn write_word(canvas: &mut CanvasEngine, x: f64, y: f64) {
        let letter = |left: f64| Stroke {
            id: ductus_core::StrokeId(0),
            style: ductus_core::StrokeStyle::default(),
            points: (0..6)
                .map(|j| {
                    let down = if j % 2 == 0 { 0.0 } else { 20.0 };
                    // As pens give them: with more digits than files keep.
                    let (x, y) = (left + f64::from(j) * 2.0 + 0.2487, y + down + 0.7461);
                    ductus_core::InkPoint::at(x, y)
                })
                .collect(),
        };
        let word = [x, x + 14.0, x + 28.0].map(letter);
        let word = Document::with_contents(PageSettings::default(), word);
        assert_eq!(canvas.canvas_mut().combine(&word), 3);
    }

    fn erase_a_letter(canvas: &mut CanvasEngine) {
        let first = canvas.canvas().document().strokes()[0].id;
        canvas.canvas_mut().select_all();
        assert!(
            canvas
                .canvas_mut()
                .replace_ink("x", false, &[first])
                .is_some()
        );
    }

    /// As when reading ends: every line now on the canvas reads as `text`.
    fn read_all(handle: &mut LibraryHandle, canvas: &CanvasEngine, page: &str, text: &str) {
        for line in ductus_hwr::find_lines(canvas.canvas().document().strokes()) {
            let (x, y, w, h) = place(line.rect);
            handle
                .apply_recognition(page, &line.key, text, x, y, w, h, "en")
                .unwrap();
        }
    }

    fn stored(handle: &LibraryHandle, page: &str) -> Vec<String> {
        let file = std::fs::read(handle.page_file(page)).unwrap();
        if is_pdf_path(page) {
            let lines = ductus_pdf::read_saved(file).unwrap().0.lines;
            return lines.into_iter().map(|l| l.text).collect();
        }
        let page = ductus_format::read_page(&String::from_utf8(file).unwrap()).unwrap();
        page.recognized.into_iter().map(|l| l.text).collect()
    }

    fn save(handle: &mut LibraryHandle, canvas: &CanvasEngine) {
        handle.save_from(canvas, &[], true).unwrap();
        assert_eq!(saved(handle), [""]);
    }

    /// Without a model or with reading turned off, nothing can be read again.
    fn stored_text_outlives_other_edits(handle: &mut LibraryHandle, page: &str) {
        let mut canvas = *crate::engine::new_canvas_engine();
        handle.load_into(page, &mut canvas).unwrap();
        write_word(&mut canvas, 50.0, 50.0);
        read_all(handle, &canvas, page, "one");
        save(handle, &canvas);
        assert_eq!(stored(handle, page), ["one"]);

        // Opened again, with something new elsewhere and at the end of the same line.
        handle.load_into(page, &mut canvas).unwrap();
        write_word(&mut canvas, 50.0, 400.0);
        save(handle, &canvas);
        assert_eq!(stored(handle, page), ["one"]);
        write_word(&mut canvas, 100.0, 50.0);
        save(handle, &canvas);
        assert_eq!(stored(handle, page), ["one"]);
        handle.load_into(page, &mut canvas).unwrap();
        save(handle, &canvas);
        assert_eq!(stored(handle, page), ["one"]);

        // Its own ink changes, and back.
        erase_a_letter(&mut canvas);
        save(handle, &canvas);
        assert!(stored(handle, page).is_empty());
        canvas.canvas_mut().undo();
        save(handle, &canvas);
        assert_eq!(stored(handle, page), ["one"]);
        erase_a_letter(&mut canvas);
        save(handle, &canvas);
        handle.load_into(page, &mut canvas).unwrap();
        save(handle, &canvas);
        assert!(stored(handle, page).is_empty());
    }

    /// A small mark is drawn into a word and erased again after the page was closed in between.
    fn stored_text_outlives_a_mark_in_it(handle: &mut LibraryHandle, page: &str) {
        let mut canvas = *crate::engine::new_canvas_engine();
        handle.load_into(page, &mut canvas).unwrap();
        let ink = canvas.canvas().document().strokes();
        let first = ink.iter().find(|s| s.points.len() == 6).unwrap().points[0];
        let mark = Stroke {
            id: ductus_core::StrokeId(0),
            style: ductus_core::StrokeStyle::default(),
            points: [8.0, 12.0]
                .map(|d| ductus_core::InkPoint::at(first.x + 12.0, first.y + d))
                .to_vec(),
        };
        let mark = Document::with_contents(PageSettings::default(), [mark]);
        assert_eq!(canvas.canvas_mut().combine(&mark), 1);
        save(handle, &canvas);
        assert_eq!(stored(handle, page), ["one"]);
        for _ in 0..2 {
            handle.load_into(page, &mut canvas).unwrap();
            save(handle, &canvas);
            assert_eq!(stored(handle, page), ["one"]);
        }
        let ink = canvas.canvas().document().strokes();
        let mark = ink.iter().find(|s| s.points.len() == 2).unwrap().id;
        canvas.canvas_mut().select_all();
        let erased = canvas.canvas_mut().replace_ink("x", false, &[mark]);
        assert!(erased.is_some());
        save(handle, &canvas);
        assert_eq!(stored(handle, page), ["one"]);
    }

    #[test]
    fn stored_text_stays_while_its_ink_does() {
        let dir = tempfile::tempdir().unwrap();
        let (mut handle, _, page) = with_page(dir.path());
        stored_text_outlives_other_edits(&mut handle, &page);
    }

    #[test]
    fn a_mark_in_a_word_comes_and_goes_without_its_text() {
        let dir = tempfile::tempdir().unwrap();
        let (mut handle, mut canvas, page) = with_page(dir.path());
        write_word(&mut canvas, 50.0, 50.0);
        read_all(&mut handle, &canvas, &page, "one");
        save(&mut handle, &canvas);
        // As an earlier version left it: another key, and nothing about the strokes.
        let file = handle.page_file(&page);
        let svg = std::fs::read_to_string(&file).unwrap();
        let mut old = ductus_format::read_page(&svg).unwrap();
        old.recognized[0].key = "0123456789abcdef".into();
        assert_eq!(std::mem::take(&mut old.recognized[0].ink).len(), 3);
        std::fs::write(&file, ductus_format::write_page(&old)).unwrap();
        stored_text_outlives_a_mark_in_it(&mut handle, &page);
    }

    #[test]
    fn a_mark_in_a_word_of_a_pdf_comes_and_goes_without_its_text() {
        if !pdf_support_problem().is_empty() {
            eprintln!("skipped: pdfium isn't here");
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let mut handle = library(dir.path());
        let lecture = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../tests/fixtures/lecture.pdf"
        );
        let page = handle.import_pdf("", lecture, true).unwrap();
        let mut canvas = *crate::engine::new_canvas_engine();
        handle.load_into(&page, &mut canvas).unwrap();
        write_word(&mut canvas, 50.0, 50.0);
        read_all(&mut handle, &canvas, &page, "one");
        save(&mut handle, &canvas);
        stored_text_outlives_a_mark_in_it(&mut handle, &page);
    }

    #[test]
    fn stored_text_stays_in_a_pdf_while_its_ink_does() {
        if !pdf_support_problem().is_empty() {
            eprintln!("skipped: pdfium isn't here");
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let mut handle = library(dir.path());
        let lecture = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../tests/fixtures/lecture.pdf"
        );
        let page = handle.import_pdf("", lecture, true).unwrap();
        assert!(is_pdf_path(&page));
        stored_text_outlives_other_edits(&mut handle, &page);
    }

    #[test]
    fn a_line_read_after_its_page_was_closed_is_stored() {
        let dir = tempfile::tempdir().unwrap();
        let (mut handle, mut canvas, page) = with_page(dir.path());
        write_word(&mut canvas, 50.0, 50.0);
        save(&mut handle, &canvas);
        handle.close_page();
        read_all(&mut handle, &canvas, &page, "late");
        assert_eq!(saved(&handle), [""]);
        assert_eq!(stored(&handle, &page), ["late"]);
    }

    #[test]
    fn a_recording_that_cannot_be_moved_waits_for_the_next_try() {
        let dir = tempfile::tempdir().unwrap();
        let (mut handle, canvas, _) = with_page(dir.path());
        let id = 20_261_229_094_500;
        let file = handle.begin_recording("gone", id).unwrap();
        let mut recorder = ductus_audio::Recorder::create(Path::new(&file), 48_000).unwrap();
        recorder.push(&vec![0.1; 100_000]).unwrap();
        recorder.finish().unwrap();
        // A file is where its folder should be.
        let folder = handle.library.recording_file("Recording", id);
        let folder = folder.parent().unwrap();
        std::fs::write(folder, "").unwrap();
        for _ in 0..2 {
            assert!(handle.keep_recording(id, "Recording", &canvas).is_err());
        }
        assert_eq!(handle.unfinished_recordings(), [id]);
        std::fs::remove_file(folder).unwrap();
        let kept = handle.keep_recording(id, "Recording", &canvas).unwrap();
        assert_eq!(handle.recordings(&kept), [id]);
        assert!(!handle.library.exists("Recording 2"));

        // One that can't be read is left alone.
        let unreadable = handle.recording_folder().join("20261229100000.ogg");
        std::fs::create_dir(unreadable).unwrap();
        let id = 20_261_229_100_000;
        assert!(handle.keep_recording(id, "Recording", &canvas).is_err());
    }

    #[test]
    fn a_recording_a_crash_left_behind_finds_its_page() {
        let dir = tempfile::tempdir().unwrap();
        let (mut handle, canvas, page) = with_page(dir.path());
        let record = |handle: &LibraryHandle, page: &str, id: u64, samples: usize| {
            let file = handle.begin_recording(page, id).unwrap();
            let mut recorder = ductus_audio::Recorder::create(Path::new(&file), 48_000).unwrap();
            recorder.push(&vec![0.1; samples]).unwrap();
            // Never finished.
            std::mem::forget(recorder);
        };
        record(&handle, &page, 20_261_229_094_500, 100_000);
        let renamed = handle.rename(&page, "Lecture").unwrap();
        handle.note_recording(&renamed, 20_261_229_094_500).unwrap();
        record(&handle, "deleted", 20_261_229_100_000, 100_000);
        record(&handle, &renamed, 20_261_229_110_000, 10);
        let left = handle.unfinished_recordings();
        assert_eq!(left.len(), 3);
        let kept: Vec<String> = left
            .into_iter()
            .map(|id| handle.keep_recording(id, "Recording", &canvas).unwrap())
            .collect();
        assert_eq!(kept, [&*renamed, "Recording", ""]);
        assert!(handle.unfinished_recordings().is_empty());
        assert_eq!(handle.recordings(&renamed), [20_261_229_094_500]);
        assert_eq!(handle.recordings("Recording"), [20_261_229_100_000]);
        let file = handle.recording_file(&renamed, 20_261_229_094_500);
        assert_eq!(
            ductus_audio::Player::open(Path::new(&file), 48_000)
                .unwrap()
                .length(),
            1993
        );
    }

    #[test]
    fn ink_on_a_pdf_survives_what_another_device_did_to_it() {
        if ductus_pdf::engine().is_err() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let mut handle = library(dir.path());
        let mut canvas = crate::engine::new_canvas_engine();
        let fixture = |name: &str| {
            let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures");
            std::fs::read(fixtures.join(name)).unwrap()
        };
        let pdf = handle
            .library
            .add_pdf("", "Lecture", &fixture("lecture.pdf"))
            .unwrap();
        let file = handle.page_file(&pdf);
        let saved_ink = || {
            let (saved, plain) = ductus_pdf::read_saved(std::fs::read(&file).unwrap()).unwrap();
            let pages = PdfFile::open(plain).unwrap().page_count();
            let on: Vec<usize> = saved.objects.iter().map(|o| o.page).collect();
            (pages, on)
        };
        handle.load_into(&pdf, &mut canvas).unwrap();
        let sheets = stack_sheets(canvas.canvas().document().pdf_sheets());
        let (x, y, ..) = sheets[2];
        canvas.add_text(x + 50.0, y + 50.0, 100.0, 20.0, "ours");

        // Theirs has one page, so ours has no place on it.
        let theirs = fixture("scan.pdf");
        std::fs::write(&file, &theirs).unwrap();
        handle.save_from(&canvas, &[], true).unwrap();
        assert_eq!(saved(&handle), [""]);
        assert_eq!(saved_ink(), (3, vec![2]));
        let copies = conflict_copies(dir.path());
        assert_eq!(copies.len(), 1);
        assert_eq!(std::fs::read(&copies[0]).unwrap(), theirs);

        std::fs::remove_file(&file).unwrap();
        handle.save_from(&canvas, &[], false).unwrap();
        assert_eq!(saved(&handle), [""]);
        assert!(!Path::new(&file).exists());
        handle.save_from(&canvas, &[], true).unwrap();
        assert_eq!(saved(&handle), [""]);
        assert_eq!(saved_ink(), (3, vec![2]));
    }

    #[test]
    fn undo_goes_back_through_page_changes_and_writing_alike() {
        if ductus_pdf::engine().is_err() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let mut handle = library(dir.path());
        let mut canvas = crate::engine::new_canvas_engine();
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures");
        let bytes = std::fs::read(fixtures.join("lecture.pdf")).unwrap();
        let pdf = handle.library.add_pdf("", "Lecture", &bytes).unwrap();
        handle.load_into(&pdf, &mut canvas).unwrap();
        // What the controller does: saved before, loaded again after.
        let change =
            |handle: &mut LibraryHandle,
             canvas: &mut CanvasEngine,
             step: &dyn Fn(&mut LibraryHandle, &CanvasEngine) -> Result<()>| {
                handle.save_from(canvas, &[], true).unwrap();
                assert_eq!(saved(handle), [""]);
                step(handle, canvas).unwrap();
                handle.load_into(&pdf, canvas).unwrap();
            };
        let keep = |pages: &[(u32, u8)]| {
            let sheet = |&(from, turns)| crate::ffi::qobject::SheetMove {
                from,
                turns,
                blank: false,
            };
            pages.iter().map(sheet).collect::<Vec<_>>()
        };
        let shown = |canvas: &CanvasEngine| {
            let doc = canvas.canvas().document();
            let texts = doc.texts().iter().map(|t| t.markdown.clone()).collect();
            (doc.pdf_sheets().len(), texts)
        };
        let is = |pages: usize, texts: &[&str]| {
            let texts: Vec<String> = texts.iter().map(|&t| t.to_owned()).collect();
            (pages, texts)
        };
        let back = |h: &mut LibraryHandle, _: &CanvasEngine| h.undo_sheets(false);
        let forward = |h: &mut LibraryHandle, _: &CanvasEngine| h.undo_sheets(true);

        canvas.add_text(50.0, 50.0, 100.0, 20.0, "one");
        change(&mut handle, &mut canvas, &|h, c| {
            h.arrange_sheets(c, keep(&[(0, 0), (1, 0)]))
        });
        canvas.add_text(50.0, 90.0, 100.0, 20.0, "two");
        canvas.add_text(50.0, 130.0, 100.0, 20.0, "three");
        change(&mut handle, &mut canvas, &|h, c| {
            h.arrange_sheets(c, keep(&[(0, 0), (1, 1)]))
        });
        assert!(!canvas.can_undo());
        assert_eq!(shown(&canvas), is(2, &["one", "two", "three"]));

        change(&mut handle, &mut canvas, &back);
        assert_eq!(shown(&canvas), is(2, &["one", "two", "three"]));
        canvas.undo();
        assert_eq!(shown(&canvas), is(2, &["one", "two"]));
        canvas.undo();
        assert_eq!(shown(&canvas), is(2, &["one"]));
        // Only undoing: the pages can still be changed again.
        handle.drop_sheet_redo(&canvas);
        assert!(!canvas.can_undo() && handle.can_undo_sheets() && handle.can_redo_sheets());
        change(&mut handle, &mut canvas, &back);
        assert_eq!(shown(&canvas), is(3, &["one"]));
        canvas.undo();
        assert_eq!(shown(&canvas), is(3, &[]));
        assert!(!canvas.can_undo() && !handle.can_undo_sheets());

        canvas.redo();
        assert!(!canvas.can_redo());
        change(&mut handle, &mut canvas, &forward);
        assert_eq!(shown(&canvas), is(2, &["one"]));
        canvas.redo();
        canvas.redo();
        change(&mut handle, &mut canvas, &forward);
        assert_eq!(shown(&canvas), is(2, &["one", "two", "three"]));
        assert!(!canvas.can_redo() && !handle.can_redo_sheets());

        // The file holds what is shown, and writing on leaves nothing to redo.
        change(&mut handle, &mut canvas, &back);
        canvas.undo();
        canvas.add_text(50.0, 170.0, 100.0, 20.0, "four");
        handle.drop_sheet_redo(&canvas);
        assert!(!canvas.can_redo() && !handle.can_redo_sheets());
        handle.save_from(&canvas, &[], true).unwrap();
        assert_eq!(saved(&handle), [""]);
        let mut again = crate::engine::new_canvas_engine();
        handle.load_into(&pdf, &mut again).unwrap();
        assert_eq!(shown(&again), is(2, &["one", "two", "four"]));
    }

    #[test]
    fn a_page_deleted_elsewhere_comes_back_only_with_changes() {
        let dir = tempfile::tempdir().unwrap();
        let (mut handle, canvas, page) = with_page(dir.path());
        let file = handle.page_file(&page);
        std::fs::remove_file(&file).unwrap();
        handle.save_from(&canvas, &[], false).unwrap();
        assert_eq!(saved(&handle), [""]);
        assert!(!Path::new(&file).exists());
        handle.save_from(&canvas, &[], true).unwrap();
        assert_eq!(saved(&handle), [""]);
        assert!(Path::new(&file).exists());
    }

    #[test]
    fn rows_start_at_the_focus_folder() {
        let dir = tempfile::tempdir().unwrap();
        let mut handle = library(dir.path());
        let canvas = crate::engine::new_canvas_engine();
        handle.create_folder("", "Uni").unwrap();
        handle.set_color("Uni", "#1f4fd1").unwrap();
        handle.create_folder("Uni", "Sem 3").unwrap();
        handle.create_folder("Uni/Sem 3", "Statik").unwrap();
        handle.create_folder("Uni/Sem 3/Statik", "VO").unwrap();
        handle
            .create_page("Uni/Sem 3/Statik/VO", "Week 1", &canvas)
            .unwrap();
        handle.create_folder("", "Other").unwrap();
        handle.create_page("Other", "Note", &canvas).unwrap();

        let rows = handle
            .rows("Uni/Sem 3/Statik", 3, false, "Uni/Sem 3", "")
            .unwrap();
        let names: Vec<_> = rows.iter().map(|r| (r.depth, r.name.as_str())).collect();
        assert_eq!(names, [(0, "Statik"), (1, "VO")]);
        assert!(rows.iter().all(|r| r.color == "#1f4fd1"));

        // Only marked folders are notebooks.
        handle
            .set_notebook("Uni/Sem 3/Statik/VO", "Statik")
            .unwrap();
        handle.add_recent("Uni/Sem 3/Statik/VO/Week 1").unwrap();
        let rows = handle.rows("", 3, true, "", "").unwrap();
        let summary: Vec<_> = rows
            .iter()
            .map(|r| (r.section.as_str(), r.name.as_str(), r.subtitle.as_str()))
            .collect();
        assert_eq!(
            summary,
            [
                ("recent", "Week 1", "Uni › Sem 3 › Statik › VO · Statik"),
                ("notebooks", "Statik", "Uni › Sem 3 › Statik › VO")
            ]
        );
        // Narrowed to that notebook: its pages, without headings or shortcuts.
        let rows = handle.rows("", 3, true, "Uni/Sem 3/Statik/VO", "").unwrap();
        let summary: Vec<_> = rows
            .iter()
            .map(|r| (r.depth, r.section.as_str(), r.name.as_str()))
            .collect();
        assert_eq!(summary, [(0, "", "Week 1"), (0, "", ""), (0, "", "")]);
        assert_eq!(rows[1].placeholder, "page");
        assert_eq!(rows[2].placeholder, "section");
        // Folders inside a notebook are sections, or groups when they hold sections.
        handle
            .create_folder("Uni/Sem 3/Statik/VO", "Exams")
            .unwrap();
        handle
            .create_folder("Uni/Sem 3/Statik/VO/Exams", "2025")
            .unwrap();
        handle.create_folder("Uni/Sem 3/Statik/VO", "Labs").unwrap();
        let rows = handle
            .rows(
                "Uni/Sem 3/Statik/VO/Exams",
                3,
                true,
                "Uni/Sem 3/Statik/VO",
                "",
            )
            .unwrap();
        let kinds: Vec<_> = rows
            .iter()
            .map(|r| (r.name.as_str(), r.kind.as_str(), r.placeholder.as_str()))
            .collect();
        assert_eq!(
            kinds,
            [
                ("Week 1", "", ""),
                ("Exams", "group", ""),
                ("2025", "section", ""),
                ("Labs", "section", ""),
                ("", "", "page"),
                ("", "", "section")
            ]
        );
        assert_eq!(relative("Uni/Sem 3", "Uni/Sem 3"), "");
        assert_eq!(relative("Uni/Sem 30/x", "Uni/Sem 3"), "Uni/Sem 30/x");
    }

    #[test]
    fn open_page_survives_rename_and_saves() {
        let dir = tempfile::tempdir().unwrap();
        let mut handle = library(dir.path());
        let mut canvas = crate::engine::new_canvas_engine();
        handle.create_folder("", "Math").unwrap();
        let page = handle.create_page("Math", "Limits", &canvas).unwrap();
        handle.load_into(&page, &mut canvas).unwrap();
        handle.rename("Math", "Mathematics").unwrap();
        assert_eq!(handle.open_page(), "Mathematics/Limits");
        handle.save_from(&canvas, &[], true).unwrap();
        assert!(dir.path().join("Notes/Mathematics/Limits.svg").is_file());
        handle.remove("Mathematics").unwrap();
        assert_eq!(handle.open_page(), "");
    }

    #[test]
    fn moving_files_waits_for_saves_being_written() {
        let dir = tempfile::tempdir().unwrap();
        let mut handle = library(dir.path());
        let mut canvas = crate::engine::new_canvas_engine();
        handle.create_folder("", "Math").unwrap();
        let page = handle.create_page("Math", "Limits", &canvas).unwrap();
        handle.load_into(&page, &mut canvas).unwrap();
        handle.save_from(&canvas, &[], true).unwrap();
        handle.rename("Math", "Calculus").unwrap();
        // The write landed before the move, not at the old place after it.
        assert!(!dir.path().join("Notes/Math").exists());
        assert!(dir.path().join("Notes/Calculus/Limits.svg").is_file());
        let saved = handle.take_saved();
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].path, "Math/Limits");
        assert_eq!(saved[0].error, "");
        assert!(!handle.saving());
    }

    #[test]
    fn the_other_half_of_a_split_follows_renames_and_deletes() {
        let dir = tempfile::tempdir().unwrap();
        let mut handle = library(dir.path());
        let mut canvas = crate::engine::new_canvas_engine();
        handle.create_folder("", "Math").unwrap();
        let a = handle.create_page("Math", "A", &canvas).unwrap();
        let b = handle.create_page("Math", "B", &canvas).unwrap();
        handle.load_into(&a, &mut canvas).unwrap();
        handle.swap_open();
        handle.load_into(&b, &mut canvas).unwrap();
        handle.rename("Math", "Maths").unwrap();
        assert_eq!(handle.parked_page(), "Maths/A");
        handle.swap_open();
        assert_eq!(handle.open_page(), "Maths/A");
        handle.remove("Maths/B").unwrap();
        assert_eq!(handle.parked_page(), "");
    }
}
