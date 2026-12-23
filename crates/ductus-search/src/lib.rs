//! The index is only a cache of the library: it can be deleted any time and is rebuilt from the files.

use ductus_core::{MathBox, TextBox};
use ductus_format::browse::moved;
use ductus_format::library::online_only;
use ductus_format::{Library, NodeKind, links};
use ductus_pdf::PageObject;
use rusqlite::{Connection, OptionalExtension, params};
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::UNIX_EPOCH;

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
const SCHEMA: u32 = 4;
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
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Kind::Title => "title",
            Kind::Text => "text",
            Kind::Math => "math",
            Kind::Ink => "ink",
            Kind::Pdf => "pdf",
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

#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub kind: Kind,
    pub text: String,
    pub page: Option<usize>,
    pub rect: Option<(f64, f64, f64, f64)>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Hit {
    pub path: String,
    pub kind: Kind,
    pub page: Option<usize>,
    pub rect: Option<(f64, f64, f64, f64)>,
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
}

struct PdfMemo {
    file: PathBuf,
    stamp: i64,
    /// `ductus_pdf::page_order`; none for a file only pdfium reads.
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
    pub rect: (f64, f64, f64, f64),
}

/// What is found in a page: its entries, and the pages it links to.
#[derive(Default, Clone)]
struct Contents {
    entries: Vec<Entry>,
    links: Vec<String>,
    scans: Vec<ScanPage>,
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
    /// `page`: whose text it is, which its links start from.
    fn add_text(&mut self, page: &str, text: &TextBox) {
        self.links.extend(links::targets(page, &text.markdown));
        self.entries.push(Entry {
            kind: Kind::Text,
            text: markdown_text(&text.markdown),
            page: None,
            rect: Some((text.x, text.y, text.width, text.height)),
        });
    }

    fn add_math(&mut self, math: &MathBox) {
        self.entries.push(Entry {
            kind: Kind::Math,
            text: math.source.clone(),
            page: None,
            rect: Some((math.x, math.y, math.width, math.height)),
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
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn modified(path: &Path) -> i64 {
    std::fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_millis() as i64)
}

fn pdf_entries(file: &ductus_pdf::PdfFile) -> Vec<Entry> {
    (0..file.page_count())
        .filter_map(|i| {
            let text = file.page_text(i).ok()?;
            let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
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

/// The pages of a PDF that are pictures and have no text of their own.
fn scans(
    rel: &str,
    path: &Path,
    file: &ductus_pdf::PdfFile,
    bytes: &[u8],
    entries: &[Entry],
) -> Vec<ScanPage> {
    let has_text: std::collections::HashSet<usize> = entries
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

fn fts_query(query: &str) -> String {
    query
        .split_whitespace()
        .map(|w| format!("\"{}\"", w.replace('"', "\"\"")))
        .collect::<Vec<_>>()
        .join(" ")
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
             CREATE TABLE IF NOT EXISTS scan_pages(path TEXT NOT NULL, file TEXT NOT NULL,
                 page INTEGER NOT NULL, key INTEGER NOT NULL, x REAL NOT NULL, y REAL NOT NULL);
             CREATE INDEX IF NOT EXISTS scan_pages_path ON scan_pages(path);
             CREATE INDEX IF NOT EXISTS scan_pages_key ON scan_pages(key);
             CREATE TABLE IF NOT EXISTS scanned(key INTEGER PRIMARY KEY, models TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS scan_lines(key INTEGER NOT NULL, text TEXT NOT NULL,
                 x REAL NOT NULL, y REAL NOT NULL, w REAL NOT NULL, h REAL NOT NULL);
             CREATE INDEX IF NOT EXISTS scan_lines_key ON scan_lines(key);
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
                let (x, y, w, h) = match e.rect {
                    Some((x, y, w, h)) => (Some(x), Some(y), Some(w), Some(h)),
                    None => (None, None, None, None),
                };
                insert.execute(params![
                    e.text,
                    path,
                    e.kind.name(),
                    e.page.map(|p| p as i64),
                    x,
                    y,
                    w,
                    h
                ])?;
                if e.kind.has_tags() {
                    for tag in tags(&e.text) {
                        tag_page.execute([path, &tag])?;
                    }
                }
            }
        }
        for scan in &contents.scans {
            let (x, y) = scan.origin;
            tx.execute(
                "INSERT INTO scan_pages(path, file, page, key, x, y) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![path, scan.file.to_string_lossy(), scan.page as i64, scan.key as i64, x, y],
            )?;
        }
        tx.execute(SCANNED_ENTRIES, [path])?;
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
        Ok(self
            .conn
            .query_row("SELECT stamp FROM files WHERE path = ?1", [path], |r| {
                r.get(0)
            })
            .optional()?)
    }

    fn page_contents(&mut self, library: &Library, rel: &str, saved: bool) -> Contents {
        let Ok(page) = library.load_page(rel) else {
            return Contents::default();
        };
        let doc = &page.document;
        let mut out = Contents::default();
        for text in doc.texts() {
            out.add_text(rel, text);
        }
        for math in doc.maths() {
            out.add_math(math);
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
        if std::fs::metadata(path).is_ok_and(|m| online_only(&m)) {
            self.skipped = true;
            return Contents::default();
        }
        let stamp = modified(path);
        if let Some(memo) = &self.pdf_memo
            && memo.file == path
            && memo.stamp == stamp
        {
            return memo.all();
        }
        let Ok((bytes, file, lines, objects)) =
            std::fs::read(path).map_err(|_| ()).and_then(|bytes| {
                let lines = ductus_pdf::read_lines(&bytes).unwrap_or_default();
                let objects = ductus_pdf::read_objects(&bytes).unwrap_or_default();
                let file = ductus_pdf::PdfFile::open(bytes.clone()).map_err(|_| ())?;
                Ok((bytes, file, lines, objects))
            })
        else {
            return Contents::default();
        };
        let mut added = Contents {
            entries: ink_entries(&file, lines),
            ..Contents::default()
        };
        for object in ductus_pdf::document_objects(file.page_sizes(), objects) {
            match object {
                PageObject::Text(text) => added.add_text(rel, &text),
                PageObject::Math(math) => added.add_math(&math),
                PageObject::Picture(..) => {}
            }
        }
        let order = ductus_pdf::page_order(&bytes).ok();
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
        let is_pdf =
            ductus_format::library::pdf_stem(path.rsplit('/').next().unwrap_or(path)).is_some();
        let file = library.file_of(path);
        if !file.is_file() {
            return self.remove(path);
        }
        let stamp = modified(&file);
        // Reading a placeholder would download it: only its name is found until it is here.
        let online = std::fs::metadata(&file).is_ok_and(|m| online_only(&m));
        let known = self.stamp_of(path)?;
        if !saved && (known == Some(stamp) || online && known == Some(UNREAD)) {
            return Ok(());
        }
        let name = path.rsplit('/').next().unwrap_or(path);
        let title = ductus_format::library::pdf_stem(name).unwrap_or(name);
        let folders = path
            .rsplit_once('/')
            .map_or("", |(f, _)| f)
            .replace('/', " ");
        let title = Entry {
            kind: Kind::Title,
            text: format!("{title} {folders}"),
            page: None,
            rect: None,
        };
        let mut contents = Contents::default();
        self.skipped = online;
        if online {
            // Only the title.
        } else if is_pdf {
            contents = self.pdf_contents(path, &file, saved);
        } else {
            contents = self.page_contents(library, path, saved);
        }
        // Read again once downloaded, which leaves the timestamp as it was.
        let stamp = if self.skipped { UNREAD } else { stamp };
        contents.entries.splice(0..0, [title]);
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
            // The PDF's own text has no place on the page.
            tx.execute(
                "DELETE FROM entries
                 WHERE path = ?1 AND page = ?2 AND kind = 'pdf' AND x IS NOT NULL",
                params![path, page],
            )?;
            tx.execute(
                &format!("{SCANNED_ENTRIES} AND p.page = ?2"),
                params![path, page],
            )?;
        }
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
        for (done, path) in files.iter().enumerate() {
            if cancel.load(Ordering::Relaxed) {
                return Ok(());
            }
            self.index_file(library, path, false)?;
            progress(Progress {
                done: done + 1,
                total,
            });
        }
        let known: Vec<String> = {
            let mut stmt = self.conn.prepare("SELECT path FROM files")?;
            stmt.query_map([], |r| r.get(0))?
                .collect::<std::result::Result<_, _>>()?
        };
        let present: std::collections::HashSet<&String> = files.iter().collect();
        for path in known.iter().filter(|p| !present.contains(p)) {
            self.remove(path)?;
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
        let mut stmt = self.conn.prepare("SELECT path, stamp FROM files")?;
        let known: HashMap<String, i64> = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<std::result::Result<_, _>>()?;
        for page in files {
            let file = library.file_of(&page);
            if known.get(&page) != Some(&modified(&file)) && may_link(&file) {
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
        let wanted: Vec<String> = query
            .split_whitespace()
            .filter(|w| w.starts_with('#'))
            .flat_map(tags)
            .collect();
        if wanted.is_empty() {
            return self.search_text(query, scope, limit, None);
        }
        let scope = if scope == Scope::Names {
            Scope::All
        } else {
            scope
        };
        self.search_text(query, scope, limit, Some(&wanted))
    }

    fn search_text(
        &self,
        query: &str,
        scope: Scope,
        limit: usize,
        wanted: Option<&[String]>,
    ) -> Result<Vec<Hit>> {
        let words: Vec<&str> = query.split_whitespace().collect();
        if scope == Scope::Names {
            return self.search_names(&words, limit);
        }
        if words.is_empty() {
            return Ok(Vec::new());
        }
        let short = words.iter().any(|w| w.chars().count() < 3);
        // Trigrams need three characters; shorter words are matched with LIKE.
        let (mut conds, mut args): (Vec<String>, Vec<String>) = if short {
            let conds = (1..=words.len())
                .map(|i| format!("text LIKE ?{i} ESCAPE '\\'"))
                .collect();
            let args = words
                .iter()
                .map(|w| {
                    let w = w
                        .replace('\\', "\\\\")
                        .replace('%', "\\%")
                        .replace('_', "\\_");
                    format!("%{w}%")
                })
                .collect();
            (conds, args)
        } else {
            (vec!["entries MATCH ?1".to_owned()], vec![fts_query(query)])
        };
        if let Scope::Page(path) = scope {
            args.push(path.to_owned());
            conds.push(format!("path = ?{} AND kind != 'title'", args.len()));
        }
        // What is left out below doesn't count.
        let most = if wanted.is_some() { -1 } else { limit as i64 };
        let sql = if short {
            format!(
                "SELECT path, kind, page, x, y, w, h, text, text FROM entries WHERE {}
                 ORDER BY kind != 'title' LIMIT {most}",
                conds.join(" AND ")
            )
        } else {
            format!(
                "SELECT path, kind, page, x, y, w, h,
                        snippet(entries, 0, char(1), char(2), '…', 48), text
                 FROM entries WHERE {}
                 ORDER BY kind != 'title', bm25(entries) LIMIT {most}",
                conds.join(" AND ")
            )
        };
        let mut stmt = self.conn.prepare(&sql)?;
        let mut rows = stmt.query(rusqlite::params_from_iter(args.iter()))?;
        let mut hits = Vec::new();
        while hits.len() < limit
            && let Some(r) = rows.next()?
        {
            let kind = Kind::from_name(&r.get::<_, String>(1)?);
            if let Some(wanted) = wanted {
                let found = tags(&r.get::<_, String>(8)?);
                if !kind.has_tags() || !wanted.iter().all(|t| found.contains(t)) {
                    continue;
                }
            }
            let rect = match (r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?) {
                (Some(x), Some(y), Some(w), Some(h)) => Some((x, y, w, h)),
                _ => None,
            };
            hits.push(Hit {
                path: r.get(0)?,
                kind,
                page: r.get::<_, Option<i64>>(2)?.map(|p| p as usize),
                rect,
                snippet: r.get(7)?,
            });
        }
        Ok(if short {
            hits.into_iter()
                .map(|h| Hit {
                    snippet: mark(&h.snippet, &words),
                    ..h
                })
                .collect()
        } else {
            hits
        })
    }

    fn search_names(&self, words: &[&str], limit: usize) -> Result<Vec<Hit>> {
        let words: Vec<String> = words.iter().map(|w| w.to_lowercase()).collect();
        let mut stmt = self.conn.prepare("SELECT path FROM files")?;
        let mut hits: Vec<(bool, String, String)> = stmt
            .query_map([], |r| r.get::<_, String>(0))?
            .filter_map(|p| {
                let path = p.ok()?;
                let file = path.rsplit('/').next().unwrap_or(&path);
                let name = ductus_format::library::pdf_stem(file)
                    .unwrap_or(file)
                    .to_lowercase();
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

fn clear(tx: &rusqlite::Transaction, path: &str) -> Result<()> {
    tx.execute("DELETE FROM entries WHERE path = ?1", [path])?;
    tx.execute("DELETE FROM links WHERE path = ?1", [path])?;
    tx.execute("DELETE FROM tags WHERE path = ?1", [path])?;
    tx.execute("DELETE FROM scan_pages WHERE path = ?1", [path])?;
    Ok(())
}

/// Text in this file may hold links; a file that would have to be downloaded isn't read.
fn may_link(file: &Path) -> bool {
    if std::fs::metadata(file).map_or(true, |m| online_only(&m)) {
        return false;
    }
    let Ok(bytes) = std::fs::read(file) else {
        return false;
    };
    if !bytes.starts_with(b"%PDF") {
        return bytes.windows(2).any(|w| w == b"](");
    }
    let objects = ductus_pdf::read_objects(&bytes).unwrap_or_default();
    objects
        .iter()
        .any(|o| matches!(&o.object, PageObject::Text(t) if t.markdown.contains("](")))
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
