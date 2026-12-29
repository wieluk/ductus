//! The index is only a cache of the library: it can be deleted any time and is rebuilt from the files.

use ductus_core::{Item, ItemRef};
use ductus_format::browse::moved;
use ductus_format::library::{online_only, pdf_stem, split};
use ductus_format::{Library, NodeKind, links};
use rusqlite::{Connection, OptionalExtension, params};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::UNIX_EPOCH;

mod similar;

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug)]
pub enum Error {
    Db(rusqlite::Error),
    Io(std::io::Error),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Db(e) => write!(f, "search index: {e}"),
            Error::Io(e) => write!(f, "search index: {e}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<rusqlite::Error> for Error {
    fn from(e: rusqlite::Error) -> Self {
        Error::Db(e)
    }
}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::Io(e)
    }
}

/// Part of the index's file name: bumped when what is indexed changes, so a new index is built.
const SCHEMA: u32 = 6;
/// A page with less text than this (a stamp, a page number) may be a scan.
const LITTLE_TEXT: usize = 20;
/// The stamp of a file indexed by name only, so the next scan looks at it again.
const UNREAD: i64 = -1;
/// Deeper folders are skipped, which also stops symlink loops.
const MAX_DEPTH: usize = 48;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Title,
    Text,
    Math,
    Ink,
    Pdf,
    /// An open item of a checklist.
    Todo,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Kind::Title => "title",
            Kind::Text => "text",
            Kind::Math => "math",
            Kind::Ink => "ink",
            Kind::Pdf => "pdf",
            Kind::Todo => "todo",
        }
    }

    /// Printed text and formulas have their own uses for the sign.
    fn has_tags(self) -> bool {
        matches!(self, Kind::Text | Kind::Ink)
    }

    fn from_name(name: &str) -> Kind {
        match name {
            "text" => Kind::Text,
            "math" => Kind::Math,
            "ink" => Kind::Ink,
            "pdf" => Kind::Pdf,
            _ => Kind::Title,
        }
    }
}

type Rect = (f64, f64, f64, f64);

#[derive(Debug, Clone, PartialEq)]
struct Entry {
    kind: Kind,
    text: String,
    page: Option<usize>,
    rect: Option<Rect>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Hit {
    pub path: String,
    pub kind: Kind,
    pub page: Option<usize>,
    pub rect: Option<Rect>,
    pub snippet: String,
}

/// Where a search looks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope<'a> {
    /// Names and contents of every page and PDF.
    All,
    /// Page and PDF names only, not the folders they are in. All of them for no words.
    Names,
    /// The contents of one page.
    Page(&'a str),
    /// The open items of checklists. All of them for no words.
    Todos,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Progress {
    pub done: usize,
    pub total: usize,
}

pub struct Index {
    conn: Connection,
    /// The PDF text read last: a page being written on is saved again and again.
    pdf_memo: Option<PdfMemo>,
    /// A placeholder was left unread while indexing the current file.
    skipped: bool,
    words: similar::Words,
}

struct PdfMemo {
    file: PathBuf,
    stamp: i64,
    /// None for a file only pdfium reads.
    order: Option<u64>,
    entries: Vec<Entry>,
    scans: Vec<ScanPage>,
    /// From what was written on the PDF, which changes while its text stays.
    added: Contents,
}

/// A page of a PDF that is only a picture, to be read by the caller.
#[derive(Debug, Clone, PartialEq)]
pub struct ScanPage {
    /// The library page or PDF it belongs to.
    pub path: String,
    pub file: PathBuf,
    pub page: usize,
    /// The same for pages that look the same.
    pub key: u64,
    /// Where the page's corner lies in the document.
    origin: (f64, f64),
}

/// A line read on such a page, in document units from the page's corner.
#[derive(Debug, Clone, PartialEq)]
pub struct ScanLine {
    pub text: String,
    pub rect: Rect,
}

/// What is found in a page: its entries, and the pages it links to.
#[derive(Default, Clone)]
struct Contents {
    entries: Vec<Entry>,
    links: Vec<String>,
    scans: Vec<ScanPage>,
    /// The open items of checklists, and the box each is in.
    todos: Vec<(String, Option<Rect>)>,
}

impl PdfMemo {
    fn all(&self) -> Contents {
        let mut all = self.added.clone();
        all.entries.extend(self.entries.iter().cloned());
        all.scans.clone_from(&self.scans);
        all
    }
}

impl Contents {
    /// `page`: whose item it is, which its links start from.
    fn add(&mut self, page: &str, item: ItemRef) {
        let (kind, text) = match item {
            ItemRef::Text(t) => {
                self.links.extend(links::targets(page, &t.markdown));
                let todos = open_todos(&t.markdown).into_iter();
                self.todos.extend(todos.map(|todo| (todo, item.area())));
                (Kind::Text, markdown_text(&t.markdown))
            }
            ItemRef::Math(m) => (Kind::Math, m.source.clone()),
            ItemRef::Stroke(_) | ItemRef::Image(_) => return,
        };
        self.entries.push(Entry {
            kind,
            text,
            page: None,
            rect: item.area(),
        });
    }
}

/// The tags in a text, lowercase and without their `#`: `#exam`, `#week-3`, but not `#3` or `C#a`.
pub fn tags(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut before = ' ';
    for (i, c) in text.char_indices() {
        if c == '#' && !before.is_alphanumeric() && !"#&/_".contains(before) {
            let tag: String = text[i + 1..]
                .chars()
                .take_while(|c| c.is_alphanumeric() || "-_".contains(*c))
                .collect();
            let tag = tag.trim_end_matches(['-', '_']).to_lowercase();
            if tag.starts_with(char::is_alphabetic) && !out.contains(&tag) {
                out.push(tag);
            }
        }
        before = c;
    }
    out
}

fn markdown_text(markdown: &str) -> String {
    use pulldown_cmark::{Event, Options, Parser};
    let mut out = String::new();
    for event in Parser::new_ext(markdown, Options::ENABLE_TASKLISTS) {
        match event {
            Event::Text(t) | Event::Code(t) => out.push_str(&t),
            Event::SoftBreak | Event::HardBreak | Event::End(_) => out.push(' '),
            _ => {}
        }
    }
    words(&out)
}

/// The items of its checklists that aren't ticked, each without those below it.
fn open_todos(markdown: &str) -> Vec<String> {
    use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
    let mut out = Vec::new();
    let mut item: Option<String> = None;
    for event in Parser::new_ext(markdown, Options::ENABLE_TASKLISTS) {
        match event {
            Event::TaskListMarker(done) => item = (!done).then(String::new),
            Event::Start(Tag::List(_)) | Event::End(TagEnd::Item) => {
                out.extend(item.take().map(|text| words(&text)));
            }
            Event::Text(t) | Event::Code(t) => item.iter_mut().for_each(|text| text.push_str(&t)),
            Event::SoftBreak | Event::HardBreak => item.iter_mut().for_each(|text| text.push(' ')),
            _ => {}
        }
    }
    out.retain(|text| !text.is_empty());
    out
}

/// With single spaces.
fn words(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn stamp(file: &std::fs::Metadata) -> i64 {
    let modified = file.modified().ok();
    modified
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_millis() as i64)
}

fn pdf_entries(file: &ductus_pdf::PdfFile) -> Vec<Entry> {
    (0..file.page_count())
        .filter_map(|i| {
            let text = words(&file.page_text(i).ok()?);
            (!text.is_empty()).then_some(Entry {
                kind: Kind::Pdf,
                text,
                page: Some(i),
                rect: None,
            })
        })
        .collect()
}

/// What was read on the scanned pages of a file becomes its entries.
const SCANNED_ENTRIES: &str = "INSERT INTO entries(text, path, kind, page, x, y, w, h)
    SELECT l.text, p.path, 'pdf', p.page, p.x + l.x, p.y + l.y, l.w, l.h
    FROM scan_pages p JOIN scan_lines l ON l.key = p.key WHERE p.path = ?1";

/// Entries by path: the full-text table itself can only be scanned for them.
const NEW_ENTRY_PATHS: &str = "INSERT INTO entry_paths SELECT rowid, path FROM entries
    WHERE rowid > (SELECT coalesce(max(entry), 0) FROM entry_paths)";

/// The pages of a PDF that are pictures and have no text of their own.
fn scans(
    rel: &str,
    path: &Path,
    file: &ductus_pdf::PdfFile,
    bytes: &[u8],
    entries: &[Entry],
) -> Vec<ScanPage> {
    let has_text: HashSet<usize> = entries
        .iter()
        .filter(|e| e.text.chars().count() >= LITTLE_TEXT)
        .filter_map(|e| e.page)
        .collect();
    if has_text.len() == file.page_count() {
        return Vec::new();
    }
    let sheets = ductus_core::stack_sheets(file.page_sizes());
    ductus_pdf::scanned_pages(bytes)
        .unwrap_or_default()
        .into_iter()
        .filter(|(page, _)| !has_text.contains(page))
        .filter_map(|(page, key)| {
            let &(x, y, _, _) = sheets.get(page)?;
            Some(ScanPage {
                path: rel.to_owned(),
                file: path.to_owned(),
                page,
                key,
                origin: (x, y),
            })
        })
        .collect()
}

fn ink_entries(file: &ductus_pdf::PdfFile, lines: Vec<ductus_pdf::ReadLine>) -> Vec<Entry> {
    let sheets = ductus_core::stack_sheets(file.page_sizes());
    lines
        .into_iter()
        .filter_map(|line| {
            let &(x0, y0, _, _) = sheets.get(line.page)?;
            let (x, y, w, h) = line.rect;
            Some(Entry {
                kind: Kind::Ink,
                text: line.text,
                page: Some(line.page),
                rect: Some((x + x0, y + y0, w, h)),
            })
        })
        .collect()
}

fn fts_query(words: &[&str]) -> String {
    let quoted = |w: &&str| format!("\"{}\"", w.replace('"', "\"\""));
    words.iter().map(quoted).collect::<Vec<_>>().join(" ")
}

/// A LIKE pattern for text with `word` in it.
fn like(word: &str) -> String {
    let word = word.replace('\\', "\\\\");
    format!("%{}%", word.replace('%', "\\%").replace('_', "\\_"))
}

impl Index {
    pub fn open(db: &Path) -> Result<Self> {
        if let Some(dir) = db.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let conn = Connection::open(db)?;
        // Readers (searches) never wait for the indexer.
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        let index = Self {
            conn,
            pdf_memo: None,
            skipped: false,
            words: similar::Words::english(),
        };
        index.ensure_schema()?;
        Ok(index)
    }

    fn ensure_schema(&self) -> Result<()> {
        self.conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS files(path TEXT PRIMARY KEY, stamp INTEGER NOT NULL);
             CREATE TABLE IF NOT EXISTS links(path TEXT NOT NULL, target TEXT NOT NULL);
             CREATE INDEX IF NOT EXISTS links_path ON links(path);
             CREATE TABLE IF NOT EXISTS tags(path TEXT NOT NULL, tag TEXT NOT NULL,
                 PRIMARY KEY(path, tag));
             CREATE TABLE IF NOT EXISTS todos(path TEXT NOT NULL, text TEXT NOT NULL,
                 x REAL, y REAL, w REAL, h REAL);
             CREATE INDEX IF NOT EXISTS todos_path ON todos(path);
             CREATE TABLE IF NOT EXISTS scan_pages(path TEXT NOT NULL, file TEXT NOT NULL,
                 page INTEGER NOT NULL, key INTEGER NOT NULL, x REAL NOT NULL, y REAL NOT NULL);
             CREATE INDEX IF NOT EXISTS scan_pages_path ON scan_pages(path);
             CREATE INDEX IF NOT EXISTS scan_pages_key ON scan_pages(key);
             CREATE TABLE IF NOT EXISTS scanned(key INTEGER PRIMARY KEY, models TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS scan_lines(key INTEGER NOT NULL, text TEXT NOT NULL,
                 x REAL NOT NULL, y REAL NOT NULL, w REAL NOT NULL, h REAL NOT NULL);
             CREATE INDEX IF NOT EXISTS scan_lines_key ON scan_lines(key);
             CREATE TABLE IF NOT EXISTS entry_paths(entry INTEGER PRIMARY KEY, path TEXT NOT NULL);
             CREATE INDEX IF NOT EXISTS entry_paths_path ON entry_paths(path);
             CREATE VIRTUAL TABLE IF NOT EXISTS entries USING fts5(
                 text, path UNINDEXED, kind UNINDEXED, page UNINDEXED,
                 x UNINDEXED, y UNINDEXED, w UNINDEXED, h UNINDEXED,
                 tokenize = 'trigram remove_diacritics 1');",
        )?;
        Ok(())
    }

    fn set_contents(&mut self, path: &str, stamp: i64, contents: &Contents) -> Result<()> {
        let tx = self.conn.transaction()?;
        clear(&tx, path)?;
        for target in &contents.links {
            tx.execute(
                "INSERT INTO links(path, target) VALUES (?1, ?2)",
                [path, target],
            )?;
        }
        {
            let mut insert = tx.prepare(
                "INSERT INTO entries(text, path, kind, page, x, y, w, h)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            )?;
            let mut tag_page =
                tx.prepare("INSERT OR IGNORE INTO tags(path, tag) VALUES (?1, ?2)")?;
            for e in contents
                .entries
                .iter()
                .filter(|e| !e.text.trim().is_empty())
            {
                let side = |of: fn(Rect) -> f64| e.rect.map(of);
                insert.execute(params![
                    e.text,
                    path,
                    e.kind.name(),
                    e.page.map(|p| p as i64),
                    side(|r| r.0),
                    side(|r| r.1),
                    side(|r| r.2),
                    side(|r| r.3),
                ])?;
                if e.kind.has_tags() {
                    for tag in tags(&e.text) {
                        tag_page.execute([path, &tag])?;
                    }
                }
            }
        }
        for (text, rect) in &contents.todos {
            let side = |of: fn(Rect) -> f64| rect.map(of);
            tx.execute(
                "INSERT INTO todos(path, text, x, y, w, h) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    path,
                    text,
                    side(|r| r.0),
                    side(|r| r.1),
                    side(|r| r.2),
                    side(|r| r.3)
                ],
            )?;
        }
        for scan in &contents.scans {
            let (x, y) = scan.origin;
            tx.execute(
                "INSERT INTO scan_pages(path, file, page, key, x, y) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![path, scan.file.to_string_lossy(), scan.page as i64, scan.key as i64, x, y],
            )?;
        }
        tx.execute(SCANNED_ENTRIES, [path])?;
        tx.execute(NEW_ENTRY_PATHS, [])?;
        tx.execute(
            "INSERT OR REPLACE INTO files(path, stamp) VALUES (?1, ?2)",
            params![path, stamp],
        )?;
        tx.commit()?;
        Ok(())
    }

    fn remove(&mut self, path: &str) -> Result<()> {
        let tx = self.conn.transaction()?;
        clear(&tx, path)?;
        tx.execute("DELETE FROM files WHERE path = ?1", [path])?;
        tx.commit()?;
        Ok(())
    }

    fn stamp_of(&self, path: &str) -> Result<Option<i64>> {
        let sql = "SELECT stamp FROM files WHERE path = ?1";
        Ok(self.conn.query_row(sql, [path], |r| r.get(0)).optional()?)
    }

    /// The timestamp each file had when it was read.
    fn stamps(&self) -> Result<HashMap<String, i64>> {
        Ok(self
            .conn
            .prepare("SELECT path, stamp FROM files")?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<std::result::Result<_, _>>()?)
    }

    fn page_contents(&mut self, library: &Library, rel: &str, saved: bool) -> Contents {
        let Ok(page) = library.load_page(rel) else {
            return Contents::default();
        };
        let doc = &page.document;
        let mut out = Contents::default();
        for item in doc.items() {
            out.add(rel, item);
        }
        for line in &page.recognized {
            out.entries.push(Entry {
                kind: Kind::Ink,
                text: line.text.clone(),
                page: None,
                rect: Some(line.rect),
            });
        }
        if let Some(name) = &page.pdf {
            let pdf = self.pdf_contents(rel, &library.assets_dir(rel).join(name), saved);
            out.entries.extend(pdf.entries);
            out.scans = pdf.scans;
        }
        out
    }

    /// `saved`: Ductus wrote the file, which changes ink but not text, unless pages were arranged.
    fn pdf_contents(&mut self, rel: &str, path: &Path, saved: bool) -> Contents {
        let Ok(meta) = std::fs::metadata(path) else {
            return Contents::default();
        };
        if online_only(&meta) {
            self.skipped = true;
            return Contents::default();
        }
        let stamp = stamp(&meta);
        if let Some(memo) = &self.pdf_memo
            && memo.file == path
            && memo.stamp == stamp
        {
            return memo.all();
        }
        let Ok(bytes) = std::fs::read(path) else {
            return Contents::default();
        };
        let Ok(file) = ductus_pdf::PdfFile::open(bytes.clone()) else {
            return Contents::default();
        };
        let notes = ductus_pdf::read_notes(&bytes).ok();
        let order = notes.as_ref().map(|n| n.page_order);
        let notes = notes.unwrap_or_default();
        let mut added = Contents {
            entries: ink_entries(&file, notes.lines),
            ..Contents::default()
        };
        for (item, _) in ductus_pdf::document_items(file.page_sizes(), Vec::new(), notes.objects) {
            added.add(rel, item.as_ref());
        }
        let (entries, scans) = match self.pdf_memo.take() {
            Some(memo) if saved && memo.file == path && memo.order == order => {
                (memo.entries, memo.scans)
            }
            _ => {
                let entries = pdf_entries(&file);
                let scans = scans(rel, path, &file, &bytes, &entries);
                (entries, scans)
            }
        };
        let memo = self.pdf_memo.insert(PdfMemo {
            file: path.to_owned(),
            stamp,
            order,
            entries,
            scans,
            added,
        });
        memo.all()
    }

    /// `saved`: just saved by Ductus, so indexed again even if the timestamp looks unchanged.
    pub fn index_file(&mut self, library: &Library, path: &str, saved: bool) -> Result<()> {
        let known = if saved { None } else { self.stamp_of(path)? };
        self.read_file(library, path, known, saved)
    }

    /// `known`: the timestamp the file had when it was read last, unless it's read anyway.
    fn read_file(
        &mut self,
        library: &Library,
        path: &str,
        known: Option<i64>,
        saved: bool,
    ) -> Result<()> {
        let file = library.file_of(path);
        let Some(meta) = std::fs::metadata(&file).ok().filter(|m| m.is_file()) else {
            return self.remove(path);
        };
        let stamp = stamp(&meta);
        // Reading a placeholder would download it: only its name is found until it is here.
        let online = online_only(&meta);
        if known == Some(stamp) || online && known == Some(UNREAD) {
            return Ok(());
        }
        let (folder, name) = split(path);
        let pdf = pdf_stem(name);
        self.skipped = online;
        let mut contents = if online {
            Contents::default()
        } else if pdf.is_some() {
            self.pdf_contents(path, &file, saved)
        } else {
            self.page_contents(library, path, saved)
        };
        let title = Entry {
            kind: Kind::Title,
            text: format!("{} {}", pdf.unwrap_or(name), folder.replace('/', " ")),
            page: None,
            rect: None,
        };
        contents.entries.insert(0, title);
        // Read again once downloaded, which leaves the timestamp as it was.
        let stamp = if self.skipped { UNREAD } else { stamp };
        self.set_contents(path, stamp, &contents)
    }

    /// The next scanned page that wasn't read with these models, other than those in `skip`.
    pub fn next_scan(&self, models: &str, skip: &[u64]) -> Result<Option<ScanPage>> {
        let sql = "SELECT p.path, p.file, p.page, p.key, p.x, p.y FROM scan_pages p
                   LEFT JOIN scanned s ON s.key = p.key AND s.models = ?1
                   WHERE s.key IS NULL ORDER BY p.path, p.page";
        let mut statement = self.conn.prepare(sql)?;
        let mut rows = statement.query([models])?;
        while let Some(r) = rows.next()? {
            let key = r.get::<_, i64>(3)? as u64;
            if skip.contains(&key) {
                continue;
            }
            return Ok(Some(ScanPage {
                path: r.get(0)?,
                file: PathBuf::from(r.get::<_, String>(1)?),
                page: r.get::<_, i64>(2)? as usize,
                key,
                origin: (r.get(4)?, r.get(5)?),
            }));
        }
        Ok(None)
    }

    /// How many different pages `next_scan` still has.
    pub fn scans_left(&self, models: &str) -> Result<usize> {
        let sql = "SELECT count(DISTINCT p.key) FROM scan_pages p
                   LEFT JOIN scanned s ON s.key = p.key AND s.models = ?1
                   WHERE s.key IS NULL";
        let count: i64 = self.conn.query_row(sql, [models], |r| r.get(0))?;
        Ok(count as usize)
    }

    /// Takes a page off the list that isn't there any more.
    pub fn forget_scan(&mut self, page: &ScanPage) -> Result<()> {
        self.conn.execute(
            "DELETE FROM scan_pages WHERE path = ?1 AND page = ?2",
            params![page.path, page.page as i64],
        )?;
        Ok(())
    }

    /// Keeps what was read on a page, and finds it wherever that page is.
    pub fn finish_scan(&mut self, key: u64, models: &str, lines: &[ScanLine]) -> Result<()> {
        let key = key as i64;
        let tx = self.conn.transaction()?;
        tx.execute("DELETE FROM scan_lines WHERE key = ?1", [key])?;
        for line in lines.iter().filter(|l| !l.text.trim().is_empty()) {
            let (x, y, w, h) = line.rect;
            tx.execute(
                "INSERT INTO scan_lines(key, text, x, y, w, h) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![key, line.text, x, y, w, h],
            )?;
        }
        tx.execute(
            "INSERT OR REPLACE INTO scanned(key, models) VALUES (?1, ?2)",
            params![key, models],
        )?;
        let places: Vec<(String, i64)> = tx
            .prepare("SELECT path, page FROM scan_pages WHERE key = ?1")?
            .query_map([key], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<std::result::Result<_, _>>()?;
        for (path, page) in places {
            drop_entries(&tx, &path, Some(page))?;
            tx.execute(
                &format!("{SCANNED_ENTRIES} AND p.page = ?2"),
                params![path, page],
            )?;
        }
        tx.execute(NEW_ENTRY_PATHS, [])?;
        tx.commit()?;
        Ok(())
    }

    pub fn update(
        &mut self,
        library: &Library,
        cancel: &AtomicBool,
        mut progress: impl FnMut(Progress),
    ) -> Result<()> {
        let mut files = Vec::new();
        collect(library, "", 0, &mut files);
        let total = files.len();
        let mut known = self.stamps()?;
        for (i, path) in files.iter().enumerate() {
            if cancel.load(Ordering::Relaxed) {
                return Ok(());
            }
            self.read_file(library, path, known.remove(path), false)?;
            progress(Progress { done: i + 1, total });
        }
        for gone in known.keys() {
            self.remove(gone)?;
        }
        Ok(())
    }

    /// The pages with links that change once `path` is renamed or moved: those that lead there,
    /// and those on what moves. Files not indexed yet are looked into.
    pub fn linked_pages(&self, library: &Library, path: &str) -> Result<Vec<String>> {
        let inside = |p: &str| moved(p, path, "").is_some();
        let mut found = BTreeSet::new();
        let mut stmt = self.conn.prepare("SELECT path, target FROM links")?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let (page, target): (String, String) = (row.get(0)?, row.get(1)?);
            if inside(&page) || inside(&target) {
                found.insert(page);
            }
        }
        let mut files = Vec::new();
        collect(library, "", 0, &mut files);
        let known = self.stamps()?;
        for page in files {
            let file = library.file_of(&page);
            let Ok(meta) = std::fs::metadata(&file) else {
                continue;
            };
            // A file that would have to be downloaded isn't read.
            if known.get(&page) != Some(&stamp(&meta)) && !online_only(&meta) && may_link(&file) {
                found.insert(page);
            }
        }
        Ok(found.into_iter().filter(|p| library.exists(p)).collect())
    }

    /// The tags starting with `start` (its `#` is optional) and how many pages have them, the most
    /// used first; on one page only, if given.
    pub fn tags_like(&self, start: &str, page: Option<&str>) -> Result<Vec<(String, usize)>> {
        let start = start.trim_start_matches('#').to_lowercase();
        let mut stmt = self.conn.prepare(
            "SELECT tag, count(*) FROM tags WHERE ?1 IS NULL OR path = ?1
             GROUP BY tag ORDER BY count(*) DESC, tag",
        )?;
        let found = stmt
            .query_map([page], |r| Ok((r.get(0)?, r.get::<_, i64>(1)? as usize)))?
            .collect::<std::result::Result<Vec<(String, usize)>, _>>()?;
        Ok(found
            .into_iter()
            .filter(|(tag, _)| tag.starts_with(&start))
            .collect())
    }

    /// Words that are tags match only whole tags: `#exam` doesn't find `#example`.
    pub fn search(&self, query: &str, scope: Scope, limit: usize) -> Result<Vec<Hit>> {
        let words: Vec<&str> = query.split_whitespace().collect();
        let wanted: Vec<String> = words
            .iter()
            .filter(|w| w.starts_with('#'))
            .flat_map(|w| tags(w))
            .collect();
        if scope == Scope::Names && wanted.is_empty() {
            return self.search_names(&words, limit);
        }
        if scope == Scope::Todos {
            return self.search_todos(&words, limit);
        }
        if words.is_empty() {
            return Ok(Vec::new());
        }
        // Trigrams need three characters; shorter words are matched with LIKE.
        let short = words.iter().any(|w| w.chars().count() < 3);
        let (mut cond, mut args) = if short {
            let conds: Vec<String> = (1..=words.len())
                .map(|i| format!("text LIKE ?{i} ESCAPE '\\'"))
                .collect();
            (conds.join(" AND "), words.iter().map(|w| like(w)).collect())
        } else {
            ("entries MATCH ?1".to_owned(), vec![fts_query(&words)])
        };
        if let Scope::Page(path) = scope {
            args.push(path.to_owned());
            cond += &format!(
                " AND kind != 'title'
                 AND rowid IN (SELECT entry FROM entry_paths WHERE path = ?{})",
                args.len()
            );
        }
        let (snippet, rank) = if short {
            ("text", "")
        } else {
            (
                "snippet(entries, 0, char(1), char(2), '…', 48)",
                ", bm25(entries)",
            )
        };
        // Tags are checked below, so any number may be left out.
        let most = if wanted.is_empty() { limit as i64 } else { -1 };
        let mut stmt = self.conn.prepare(&format!(
            "SELECT path, kind, page, x, y, w, h, {snippet}, text FROM entries
             WHERE {cond} ORDER BY kind != 'title'{rank} LIMIT {most}"
        ))?;
        let mut rows = stmt.query(rusqlite::params_from_iter(&args))?;
        let mut hits = Vec::new();
        while hits.len() < limit
            && let Some(r) = rows.next()?
        {
            let kind = Kind::from_name(&r.get::<_, String>(1)?);
            if !wanted.is_empty() {
                let found = tags(&r.get::<_, String>(8)?);
                if !kind.has_tags() || !wanted.iter().all(|t| found.contains(t)) {
                    continue;
                }
            }
            let rect = rect_at(r, 3)?;
            let snippet: String = r.get(7)?;
            hits.push(Hit {
                path: r.get(0)?,
                kind,
                page: r.get::<_, Option<i64>>(2)?.map(|p| p as usize),
                rect,
                snippet: if short {
                    mark(&snippet, &words)
                } else {
                    snippet
                },
            });
        }
        Ok(hits)
    }

    /// By page, and on each in the order they were written down.
    fn search_todos(&self, words: &[&str], limit: usize) -> Result<Vec<Hit>> {
        let mut stmt = self
            .conn
            .prepare("SELECT path, text, x, y, w, h FROM todos ORDER BY path, rowid")?;
        let mut rows = stmt.query([])?;
        let mut hits = Vec::new();
        while hits.len() < limit
            && let Some(r) = rows.next()?
        {
            let text: String = r.get(1)?;
            if !words.iter().all(|w| find_chars(&text, w).is_some()) {
                continue;
            }
            hits.push(Hit {
                path: r.get(0)?,
                kind: Kind::Todo,
                page: None,
                rect: rect_at(r, 2)?,
                snippet: mark(&text, words),
            });
        }
        Ok(hits)
    }

    fn search_names(&self, words: &[&str], limit: usize) -> Result<Vec<Hit>> {
        let words: Vec<String> = words.iter().map(|w| w.to_lowercase()).collect();
        let mut stmt = self.conn.prepare("SELECT path FROM files")?;
        let mut hits: Vec<(bool, String, String)> = stmt
            .query_map([], |r| r.get::<_, String>(0))?
            .filter_map(|p| {
                let path = p.ok()?;
                let file = split(&path).1;
                let name = pdf_stem(file).unwrap_or(file).to_lowercase();
                words.iter().all(|w| name.contains(w.as_str())).then(|| {
                    let first = words.first().is_none_or(|w| name.starts_with(w.as_str()));
                    (!first, name, path)
                })
            })
            .collect();
        // Names starting with the query first, then alphabetical.
        hits.sort();
        Ok(hits
            .into_iter()
            .take(limit)
            .map(|(_, _, path)| Hit {
                path,
                kind: Kind::Title,
                page: None,
                rect: None,
                snippet: String::new(),
            })
            .collect())
    }
}

/// The box in the four columns from `first` on, if there is one.
fn rect_at(row: &rusqlite::Row, first: usize) -> Result<Option<Rect>> {
    let side = |i| row.get::<_, Option<f64>>(first + i);
    Ok(match (side(0)?, side(1)?, side(2)?, side(3)?) {
        (Some(x), Some(y), Some(w), Some(h)) => Some((x, y, w, h)),
        _ => None,
    })
}

fn clear(tx: &rusqlite::Transaction, path: &str) -> Result<()> {
    drop_entries(tx, path, None)?;
    for table in ["links", "tags", "todos", "scan_pages"] {
        tx.execute(&format!("DELETE FROM {table} WHERE path = ?1"), [path])?;
    }
    Ok(())
}

/// Takes out what is known of `path`, or only what was read on one scanned page.
fn drop_entries(tx: &rusqlite::Transaction, path: &str, scanned: Option<i64>) -> Result<()> {
    // The PDF's own text has no place on the page.
    let old: Vec<i64> = tx
        .prepare(
            "SELECT rowid FROM entries
             WHERE rowid IN (SELECT entry FROM entry_paths WHERE path = ?1)
             AND (?2 IS NULL OR page = ?2 AND kind = 'pdf' AND x IS NOT NULL)",
        )?
        .query_map(params![path, scanned], |r| r.get(0))?
        .collect::<std::result::Result<_, _>>()?;
    let mut entry = tx.prepare("DELETE FROM entries WHERE rowid = ?1")?;
    let mut place = tx.prepare("DELETE FROM entry_paths WHERE entry = ?1")?;
    for id in old {
        entry.execute([id])?;
        place.execute([id])?;
    }
    Ok(())
}

/// Text in this file may hold links.
fn may_link(file: &Path) -> bool {
    let Ok(bytes) = std::fs::read(file) else {
        return false;
    };
    if !bytes.starts_with(b"%PDF") {
        return bytes.windows(2).any(|w| w == b"](");
    }
    let notes = ductus_pdf::read_notes(&bytes).unwrap_or_default();
    let mut objects = notes.objects.iter();
    objects.any(|o| matches!(&o.item, Item::Text(t) if t.markdown.contains("](")))
}

fn collect(library: &Library, folder: &str, depth: usize, out: &mut Vec<String>) {
    if depth > MAX_DEPTH {
        return;
    }
    let Ok(nodes) = library.list(folder) else {
        return;
    };
    for node in nodes.iter() {
        match node.kind {
            NodeKind::Page | NodeKind::Pdf => out.push(node.path.clone()),
            NodeKind::Folder => collect(library, &node.path, depth + 1, out),
            NodeKind::File => {}
        }
    }
}

/// `text` lowercased, and for each of its bytes the index of the character in `text` it came from:
/// lowercasing changes byte lengths (ẞ, İ), so positions must be mapped back.
fn lowered(text: &str) -> (String, Vec<usize>) {
    let mut lower = String::with_capacity(text.len());
    let mut origin = Vec::with_capacity(text.len());
    for (i, c) in text.chars().enumerate() {
        let start = lower.len();
        lower.extend(c.to_lowercase());
        origin.resize(origin.len() + lower.len() - start, i);
    }
    (lower, origin)
}

/// The characters of `text` that `word` matches, ignoring case.
fn find_chars(text: &str, word: &str) -> Option<(usize, usize)> {
    let word = word.to_lowercase();
    if word.is_empty() {
        return None;
    }
    let (lower, origin) = lowered(text);
    let at = lower.find(&word)?;
    Some((origin[at], origin[at + word.len() - 1] + 1))
}

fn mark(text: &str, words: &[&str]) -> String {
    let chars: Vec<char> = text.chars().collect();
    let at = words
        .first()
        .and_then(|w| find_chars(text, w))
        .map_or(0, |(start, _)| start);
    let start = at.saturating_sub(30);
    let end = (at + 50).min(chars.len());
    let mut excerpt: Vec<char> = chars[start..end].to_vec();
    for w in words {
        let current: String = excerpt.iter().collect();
        if let Some((a, b)) = find_chars(&current, w) {
            excerpt.insert(b, '\u{2}');
            excerpt.insert(a, '\u{1}');
        }
    }
    let mut out = String::new();
    if start > 0 {
        out.push('…');
    }
    out.extend(excerpt);
    if end < chars.len() {
        out.push('…');
    }
    out
}

pub fn index_path(cache_dir: &Path, library_root: &Path) -> PathBuf {
    cache_dir.join(format!(
        "search-{}-v{SCHEMA}.sqlite",
        ductus_format::library_key(library_root)
    ))
}

#[cfg(test)]
mod tests;
