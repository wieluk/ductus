use super::*;
use ductus_core::{PageSettings, StrokeId, TextBox};
use ductus_format::{PageFile, RecognizedLine};

fn library() -> (tempfile::TempDir, Library) {
    let dir = tempfile::tempdir().unwrap();
    let lib = Library::open(dir.path().join("Notes"), &dir.path().join("app")).unwrap();
    (dir, lib)
}

fn write_page(lib: &mut Library, rel: &str, text: &str, recognized: &str) {
    let (folder, name) = rel.rsplit_once('/').unwrap();
    lib.create_folder("", folder).ok();
    let path = lib
        .create_page(folder, name, PageSettings::default())
        .unwrap();
    let mut page: PageFile = lib.load_page(&path).unwrap();
    page.document = page.document.with([TextBox {
        id: StrokeId(0),
        markdown: text.into(),
        x: 10.0,
        y: 20.0,
        width: 200.0,
        height: 40.0,
        angle: 0.0,
        scale: 1.0,
    }]);
    page.recognized = vec![RecognizedLine {
        key: "k".into(),
        text: recognized.into(),
        rect: (10.0, 300.0, 250.0, 30.0),
        lang: Some("de".into()),
    }];
    lib.save_page(&path, &page).unwrap();
}

#[test]
fn finds_names_text_and_handwriting_with_their_place() {
    let (dir, mut lib) = library();
    write_page(
        &mut lib,
        "Analysis/Grenzwerte",
        "**Konvergenz** einer Folge",
        "Cauchy-Kriterium",
    );
    write_page(
        &mut lib,
        "Algebra/Gruppen",
        "Ein *Homomorphismus*",
        "Kern und Bild",
    );
    let mut index = Index::open(&dir.path().join("index.sqlite")).unwrap();
    let mut seen = Progress::default();
    index
        .update(&lib, &AtomicBool::new(false), |p| seen = p)
        .unwrap();
    assert_eq!(seen, Progress { done: 2, total: 2 });

    let hits = index.search("vergenz", Scope::All, 10).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].path, "Analysis/Grenzwerte");
    assert_eq!(hits[0].kind, Kind::Text);
    assert_eq!(hits[0].rect, Some((10.0, 20.0, 200.0, 40.0)));
    assert!(hits[0].snippet.contains("\u{1}vergenz\u{2}") || hits[0].snippet.contains("\u{1}"));

    let hits = index.search("cauchy", Scope::All, 10).unwrap();
    assert_eq!(hits[0].kind, Kind::Ink);
    assert_eq!(hits[0].rect, Some((10.0, 300.0, 250.0, 30.0)));

    let hits = index.search("algebra", Scope::All, 10).unwrap();
    assert_eq!(hits[0].kind, Kind::Title);
    assert_eq!(hits[0].path, "Algebra/Gruppen");

    assert_eq!(index.search("kern bild", Scope::All, 10).unwrap().len(), 1);
    assert_eq!(index.search("ein ho", Scope::All, 10).unwrap().len(), 1);
    assert!(index.search("kern xyz", Scope::All, 10).unwrap().is_empty());
    assert_eq!(index.search("Konvérgenz", Scope::All, 10).unwrap().len(), 1);
}

#[test]
fn updates_follow_changes_and_deletions() {
    let (dir, mut lib) = library();
    write_page(&mut lib, "Physik/Optik", "Brechung", "Linse");
    let mut index = Index::open(&dir.path().join("index.sqlite")).unwrap();
    let cancel = AtomicBool::new(false);
    index.update(&lib, &cancel, |_| {}).unwrap();
    assert_eq!(index.search("brechung", Scope::All, 10).unwrap().len(), 1);
    lib.delete("Physik/Optik").unwrap();
    index.update(&lib, &cancel, |_| {}).unwrap();
    assert!(index.search("brechung", Scope::All, 10).unwrap().is_empty());
}

#[test]
fn scopes_narrow_to_names_or_one_page() {
    let (dir, mut lib) = library();
    write_page(
        &mut lib,
        "Analysis/Grenzwerte",
        "Folgen und Reihen",
        "Cauchy",
    );
    write_page(&mut lib, "Analysis/Reihen", "Majorante", "Wurzel");
    let mut index = Index::open(&dir.path().join("index.sqlite")).unwrap();
    index.update(&lib, &AtomicBool::new(false), |_| {}).unwrap();

    let names = index.search("reihen", Scope::Names, 10).unwrap();
    assert_eq!(names.len(), 1);
    assert_eq!(names[0].path, "Analysis/Reihen");
    // Folders aren't part of a name.
    assert!(
        index
            .search("analysis", Scope::Names, 10)
            .unwrap()
            .is_empty()
    );
    assert_eq!(index.search("reihen", Scope::All, 10).unwrap().len(), 2);

    let page = index
        .search("reihen", Scope::Page("Analysis/Grenzwerte"), 10)
        .unwrap();
    assert_eq!(page.len(), 1);
    assert_eq!(page[0].kind, Kind::Text);
    // The page's own name isn't a match on it.
    assert!(
        index
            .search("reihen", Scope::Page("Analysis/Reihen"), 10)
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        index
            .search("wu", Scope::Page("Analysis/Reihen"), 10)
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn snippets_mark_words_whose_lowercase_is_longer_or_shorter() {
    // ẞ lowercases to 3 bytes → 2, İ from 2 bytes → 3: positions must still line up.
    assert_eq!(
        mark("STRAẞE nach İzmir", &["straße", "izmir"]).replace(['\u{1}', '\u{2}'], "|"),
        "|STRAẞE| nach İzmir"
    );
    let marked = mark("İİİİ word", &["word"]);
    assert_eq!(marked, "İİİİ \u{1}word\u{2}");
    assert_eq!(mark("nothing here", &["absent"]), "nothing here");
}

#[test]
fn linked_pages_are_known_before_a_move_even_unindexed() {
    let (dir, mut lib) = library();
    write_page(&mut lib, "Math/Limits", "[Sums](Sums.svg)", "");
    write_page(&mut lib, "Math/Sums", "No links", "");
    write_page(
        &mut lib,
        "Other/Plan",
        "First [these](../Math/Sums.svg)",
        "",
    );
    write_page(&mut lib, "Other/Shop", "Bread", "");
    let mut index = Index::open(&dir.path().join("index.sqlite")).unwrap();
    let linking = ["Math/Limits", "Other/Plan"];
    // Before the first scan, the files themselves tell.
    assert_eq!(index.linked_pages(&lib, "Math/Sums").unwrap(), linking);
    index.update(&lib, &AtomicBool::new(false), |_| {}).unwrap();
    assert_eq!(index.linked_pages(&lib, "Math/Sums").unwrap(), linking);
    assert_eq!(index.linked_pages(&lib, "Math").unwrap(), linking);
    assert_eq!(index.linked_pages(&lib, "Other").unwrap(), ["Other/Plan"]);
    assert!(index.linked_pages(&lib, "Other/Shop").unwrap().is_empty());
    // Every page can be linked to.
    assert_eq!(index.search("", Scope::Names, 10).unwrap().len(), 4);
    assert!(index.search("", Scope::All, 10).unwrap().is_empty());
}

#[test]
fn a_scanned_page_is_found_once_read_and_read_only_once() {
    let scan = include_bytes!("../../../tests/fixtures/scan.pdf");
    let (dir, mut lib) = library();
    lib.create_folder("", "Books").unwrap();
    lib.save_pdf("Books/scan.pdf", scan).unwrap();
    let mut index = Index::open(&dir.path().join("index.sqlite")).unwrap();
    let never = AtomicBool::new(false);
    index.update(&lib, &never, |_| {}).unwrap();
    assert_eq!(index.scans_left("a").unwrap(), 1);
    let page = index.next_scan("a", &[]).unwrap().unwrap();
    assert_eq!((page.path.as_str(), page.page), ("Books/scan.pdf", 0));
    assert_eq!(index.next_scan("a", &[page.key]).unwrap(), None);

    let line = |text: &str| ScanLine {
        text: text.into(),
        rect: (10.0, 20.0, 100.0, 15.0),
    };
    let key = page.key;
    index
        .finish_scan(key, "a", &[line("Photosynthesis")])
        .unwrap();
    assert_eq!(index.next_scan("a", &[]).unwrap(), None);
    let hits = index.search("synthesis", Scope::All, 10).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!((hits[0].kind, hits[0].page), (Kind::Pdf, Some(0)));
    let first = hits[0].rect.unwrap();

    // Saved again, and as the second page of another PDF: known at once.
    index.index_file(&lib, "Books/scan.pdf", true).unwrap();
    let two = ductus_pdf::merge(&[scan.to_vec(), scan.to_vec()]).unwrap();
    lib.save_pdf("Books/two.pdf", &two).unwrap();
    index.update(&lib, &never, |_| {}).unwrap();
    assert_eq!(index.scans_left("a").unwrap(), 0);
    let hits = index.search("synthesis", Scope::All, 10).unwrap();
    assert_eq!(hits.len(), 3);
    let second = hits.iter().find(|h| h.page == Some(1)).unwrap();
    assert!(second.rect.unwrap().1 > first.1 + 100.0);

    // Other models read it again, and what they read replaces the rest.
    assert_eq!(index.scans_left("b").unwrap(), 1);
    index.finish_scan(key, "b", &[line("Chlorophyll")]).unwrap();
    assert!(
        index
            .search("synthesis", Scope::All, 10)
            .unwrap()
            .is_empty()
    );
    assert_eq!(index.search("chloro", Scope::All, 10).unwrap().len(), 3);

    std::fs::remove_file(lib.file_of("Books/two.pdf")).unwrap();
    index.update(&lib, &never, |_| {}).unwrap();
    assert_eq!(index.search("chloro", Scope::All, 10).unwrap().len(), 1);
}

#[test]
fn tags_are_words_after_a_sign() {
    assert_eq!(
        tags("#Exam, (#week-3) and #übung_2. #exam again; #to-do-"),
        ["exam", "week-3", "übung_2", "to-do"]
    );
    assert!(tags("# title, #3, C#, a#b, ##x, &#x41; url/#part # ").is_empty());
}

#[test]
fn tags_find_whole_tags_and_are_counted() {
    let (dir, mut lib) = library();
    // Escaped as the text boxes store it; a heading is no tag.
    write_page(&mut lib, "Math/Limits", "\\#exam on Monday", "");
    write_page(&mut lib, "Math/Sums", "See \\#example", "#Exam");
    write_page(&mut lib, "Other/Plan", "# exam", "");
    let mut index = Index::open(&dir.path().join("index.sqlite")).unwrap();
    index.update(&lib, &AtomicBool::new(false), |_| {}).unwrap();
    let counted = |start, page| index.tags_like(start, page).unwrap();
    assert_eq!(
        counted("#", None),
        [("exam".into(), 2), ("example".into(), 1)]
    );
    assert_eq!(counted("#EXAMP", None), [("example".into(), 1)]);
    assert_eq!(counted("", Some("Math/Limits")), [("exam".into(), 1)]);
    let mut hits = index.search("#exam", Scope::All, 10).unwrap();
    hits.sort_by(|a, b| a.path.cmp(&b.path));
    let found: Vec<_> = hits.iter().map(|h| (h.path.as_str(), h.kind)).collect();
    assert_eq!(
        found,
        [("Math/Limits", Kind::Text), ("Math/Sums", Kind::Ink)]
    );
    assert_eq!(
        index.search("#exam monday", Scope::All, 10).unwrap().len(),
        1
    );
    assert_eq!(index.search("#exam", Scope::All, 1).unwrap().len(), 1);
    lib.delete("Math/Sums").unwrap();
    index.update(&lib, &AtomicBool::new(false), |_| {}).unwrap();
    assert_eq!(index.tags_like("", None).unwrap(), [("exam".into(), 1)]);
}

#[test]
fn open_todos_are_listed_until_ticked() {
    let (dir, mut lib) = library();
    let list =
        "- [ ] Read chapter **3**\n- [x] Print\n- [ ] Hand in\n  - [ ] Sign it\n- [ ] \n\nNo item";
    write_page(&mut lib, "Math/Limits", list, "");
    write_page(&mut lib, "Other/Plan", "- plain\n- [ ] Read the plan", "");
    let mut index = Index::open(&dir.path().join("index.sqlite")).unwrap();
    index.update(&lib, &AtomicBool::new(false), |_| {}).unwrap();
    let todos = |index: &Index, words: &str| -> Vec<(String, String)> {
        let hits = index.search(words, Scope::Todos, 10).unwrap();
        assert!(
            hits.iter()
                .all(|h| h.kind == Kind::Todo && h.rect.is_some())
        );
        hits.into_iter().map(|h| (h.path, h.snippet)).collect()
    };
    let row = |path: &str, text: &str| (path.to_owned(), text.to_owned());
    assert_eq!(
        todos(&index, ""),
        [
            row("Math/Limits", "Read chapter 3"),
            row("Math/Limits", "Hand in"),
            row("Math/Limits", "Sign it"),
            row("Other/Plan", "Read the plan"),
        ]
    );
    assert_eq!(
        todos(&index, "read plan"),
        [row("Other/Plan", "\u{1}Read\u{2} the \u{1}plan\u{2}")]
    );

    let mut page = lib.load_page("Other/Plan").unwrap();
    let mut text = page.document.texts()[0].clone();
    text.markdown = "- [x] Read the plan".into();
    page.document.replace(&[text.into()]);
    lib.save_page("Other/Plan", &page).unwrap();
    index.index_file(&lib, "Other/Plan", true).unwrap();
    assert!(todos(&index, "plan").is_empty());
}
