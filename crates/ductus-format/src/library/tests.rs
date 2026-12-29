use super::*;
use ductus_core::{Command, History, InkPoint, Rgba, Stroke, StrokeStyle};

fn lib() -> (tempfile::TempDir, Library) {
    let dir = tempfile::tempdir().unwrap();
    let lib = Library::open(dir.path().join("Notes"), &dir.path().join("app")).unwrap();
    (dir, lib)
}

/// The folders, pages and PDFs in a folder, as listed.
fn names(lib: &Library, folder: &str) -> Vec<String> {
    lib.child_names(folder).unwrap()
}

fn page_with_stroke(id: &str) -> PageFile {
    let mut doc = Document::new();
    let mut history = History::new();
    let stroke = Stroke {
        id: doc.alloc_id(),
        style: StrokeStyle::default(),
        points: vec![InkPoint::at(10.0, 10.0)],
    };
    history.apply(&mut doc, Command::add(stroke));
    PageFile {
        id: id.into(),
        document: doc,
        pdf: None,
        recognized: Vec::new(),
        pictures: Default::default(),
    }
}

#[test]
fn builds_a_notebook_tree_in_creation_order() {
    let (_d, mut lib) = lib();
    lib.create_folder("", "Physics").unwrap();
    lib.create_folder("", "Math").unwrap();
    lib.create_folder("Math", "Analysis").unwrap();
    lib.create_page("Math/Analysis", "Limits", PageSettings::default())
        .unwrap();
    lib.create_page("Math/Analysis", "Derivatives", PageSettings::default())
        .unwrap();

    assert_eq!(
        names(&lib, ""),
        ["Physics", "Math"],
        "creation order, not alphabetical"
    );
    let analysis = lib.list("Math/Analysis").unwrap();
    assert_eq!(names(&lib, "Math/Analysis"), ["Limits", "Derivatives"]);
    assert_eq!(analysis[0].kind, NodeKind::Page);
    assert_eq!(analysis[0].path, "Math/Analysis/Limits");
    assert!(lib.root().join("Math/Analysis/Limits.svg").is_file());
}

#[test]
fn rename_keeps_position_and_contents() {
    let (_d, mut lib) = lib();
    lib.create_folder("", "A").unwrap();
    lib.create_folder("", "B").unwrap();
    lib.create_folder("", "C").unwrap();
    lib.create_page("B", "Page", PageSettings::default())
        .unwrap();
    let new = lib.rename("B", "Bee").unwrap();
    assert_eq!(new, "Bee");
    assert_eq!(names(&lib, ""), ["A", "Bee", "C"]);
    assert_eq!(names(&lib, "Bee"), ["Page"]);

    assert_eq!(lib.rename("Bee/Page", "Renamed").unwrap(), "Bee/Renamed");
    assert!(lib.load_page("Bee/Renamed").is_ok());

    // Dots in a name are part of it, not an extension.
    let dated = lib.rename("Bee/Renamed", "18.05.2026").unwrap();
    let page = lib.load_page(&dated).unwrap();
    lib.save_page(&dated, &page).unwrap();
    assert_eq!(names(&lib, "Bee"), ["18.05.2026"]);

    // A notebook is called like its folder, even when it was named otherwise.
    lib.set_notebook("A", Some("Physics")).unwrap();
    assert_eq!(lib.rename("A", "Mechanics").unwrap(), "Mechanics");
    assert_eq!(lib.notebook_name("Mechanics").as_deref(), Some("Mechanics"));
    lib.set_notebook("C", Some("Physics")).unwrap();
    lib.rename("C", "C").unwrap();
    assert_eq!(lib.notebook_name("C").as_deref(), Some("C"));
}

#[test]
fn names_are_validated_and_kept_unique() {
    let (_d, mut lib) = lib();
    lib.create_page("", "Untitled page", PageSettings::default())
        .unwrap();
    assert_eq!(lib.unique_name("", "Untitled page"), "Untitled page 2");
    assert!(matches!(
        lib.create_page("", "Untitled page", PageSettings::default()),
        Err(Error::Invalid(_))
    ));
    for bad in ["", "  ", ".hidden", "a/b", "a\\b", "what?", "trailing."] {
        assert!(lib.create_folder("", bad).is_err(), "{bad:?} accepted");
    }
    assert_eq!(validate_name("  Spaced  ").unwrap(), "Spaced");
}

#[test]
fn delete_moves_to_trash() {
    let (_d, mut lib) = lib();
    lib.create_folder("", "Old").unwrap();
    lib.create_page("Old", "Notes", PageSettings::default())
        .unwrap();
    lib.delete("Old").unwrap();
    assert!(names(&lib, "").is_empty());
    let trash: Vec<_> = fs::read_dir(lib.data_dir().join("trash"))
        .unwrap()
        .collect();
    assert_eq!(trash.len(), 1);
    let trashed = trash[0].as_ref().unwrap().path();
    assert!(trashed.join("Notes.svg").is_file());
}

#[test]
fn move_between_folders_and_reorder() {
    let (_d, mut lib) = lib();
    lib.create_folder("", "Math").unwrap();
    lib.create_folder("", "Physics").unwrap();
    for name in ["One", "Two", "Three"] {
        lib.create_page("Math", name, PageSettings::default())
            .unwrap();
    }
    lib.move_to("Math/Three", "Math", Some(0)).unwrap();
    assert_eq!(names(&lib, "Math"), ["Three", "One", "Two"]);
    lib.create_page("Physics", "Waves", PageSettings::default())
        .unwrap();
    assert_eq!(
        lib.move_to("Math/One", "Physics", Some(0)).unwrap(),
        "Physics/One"
    );
    assert_eq!(names(&lib, "Math"), ["Three", "Two"]);
    assert_eq!(names(&lib, "Physics"), ["One", "Waves"]);
    lib.create_folder("Math", "Inner").unwrap();
    assert!(lib.move_to("Math", "Math/Inner", None).is_err());
}

#[test]
fn saves_atomically_and_round_trips() {
    let (_d, mut lib) = lib();
    let rel = lib.create_page("", "Ink", PageSettings::default()).unwrap();
    let id = lib.load_page(&rel).unwrap().id;
    lib.save_page(&rel, &page_with_stroke(&id)).unwrap();
    let loaded = lib.load_page(&rel).unwrap();
    assert_eq!(loaded.id, id);
    assert_eq!(loaded.document.strokes().len(), 1);
    let leftovers: Vec<_> = fs::read_dir(lib.root())
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_name().to_string_lossy().contains(".tmp-"))
        .collect();
    assert!(leftovers.is_empty(), "temporary files left behind");
}

#[test]
fn history_keeps_previous_versions_within_limits() {
    let dir = tempfile::tempdir().unwrap();
    let mut lib = Library::with_policy(
        dir.path(),
        &dir.path().join(".app"),
        HistoryPolicy {
            interval: Duration::ZERO,
            keep: 3,
            ..HistoryPolicy::default()
        },
    )
    .unwrap();
    let rel = lib
        .create_page("", "Page", PageSettings::default())
        .unwrap();
    let page = page_with_stroke("0123abcd");
    for _ in 0..5 {
        lib.save_page(&rel, &page).unwrap();
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(lib.history("0123abcd").unwrap().len(), 3);

    let mut lib = Library::open(dir.path(), &dir.path().join(".app")).unwrap();
    let before = lib.history("0123abcd").unwrap().len();
    lib.save_page(&rel, &page).unwrap();
    lib.save_page(&rel, &page).unwrap();
    assert_eq!(lib.history("0123abcd").unwrap().len(), before + 1);
}

#[test]
fn large_histories_keep_only_the_newest_versions() {
    let dir = tempfile::tempdir().unwrap();
    let mut lib = Library::with_policy(
        dir.path(),
        &dir.path().join(".app"),
        HistoryPolicy {
            interval: Duration::ZERO,
            keep: 30,
            max_bytes: 1,
        },
    )
    .unwrap();
    let rel = lib
        .create_page("", "Page", PageSettings::default())
        .unwrap();
    let page = page_with_stroke("0123abcd");
    for _ in 0..8 {
        lib.save_page(&rel, &page).unwrap();
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(lib.history("0123abcd").unwrap().len(), MIN_VERSIONS);
}

#[test]
fn sync_conflict_copies_are_flagged() {
    let (_d, mut lib) = lib();
    lib.create_page("", "Page", PageSettings::default())
        .unwrap();
    let svg = fs::read(lib.root().join("Page.svg")).unwrap();
    fs::write(
        lib.root()
            .join("Page.sync-conflict-20261021-120000-ABC.svg"),
        &svg,
    )
    .unwrap();
    fs::write(
        lib.root().join("Page (conflicted copy 2026-10-21).svg"),
        &svg,
    )
    .unwrap();
    let nodes = lib.list("").unwrap();
    let (flagged, fine): (Vec<_>, Vec<_>) = nodes.iter().partition(|n| n.conflict);
    assert_eq!(flagged.len(), 2);
    assert!(fine.iter().any(|n| n.name == "Page"));
}

#[test]
fn a_pdfs_versions_follow_it() {
    let (_d, mut lib) = lib();
    lib.create_folder("", "Math").unwrap();
    let rel = lib.add_pdf("Math", "Doc", b"one").unwrap();
    lib.save_pdf(&rel, b"two").unwrap();
    let renamed = lib.rename(&rel, "Script").unwrap();
    assert_eq!(lib.versions(&renamed).unwrap().len(), 1);
    lib.rename("Math", "Analysis").unwrap();
    assert_eq!(lib.versions("Analysis/Script.pdf").unwrap().len(), 1);
    // Another PDF under the old name starts without any.
    lib.create_folder("", "Math").unwrap();
    let other = lib.add_pdf("Math", "Doc", b"other").unwrap();
    assert!(lib.versions(&other).unwrap().is_empty());
}

#[test]
fn a_deleted_pdf_takes_its_versions_along() {
    let (_d, mut lib) = lib();
    lib.create_folder("", "Math").unwrap();
    let rel = lib.add_pdf("Math", "Doc", b"one").unwrap();
    lib.save_pdf(&rel, b"two").unwrap();
    let id = lib.delete(&rel).unwrap();
    // Another PDF under its name starts without any, and gets its own from the first save on.
    assert_eq!(lib.add_pdf("Math", "Doc", b"other").unwrap(), rel);
    assert!(lib.versions(&rel).unwrap().is_empty());
    lib.save_pdf(&rel, b"other two").unwrap();
    assert_eq!(kept(&lib, &rel), [b"other"]);
    let back = lib.restore(&id).unwrap();
    assert_eq!(back, "Math/Doc 2.pdf");
    assert_eq!(kept(&lib, &back), [b"one"]);
    // The same inside a folder.
    let id = lib.delete("Math").unwrap();
    lib.create_folder("", "Math").unwrap();
    lib.add_pdf("Math", "Doc", b"new").unwrap();
    assert!(lib.versions(&rel).unwrap().is_empty());
    assert_eq!(lib.restore(&id).unwrap(), "Math 2");
    assert_eq!(kept(&lib, "Math 2/Doc.pdf"), [b"other"]);
    assert_eq!(kept(&lib, "Math 2/Doc 2.pdf"), [b"one"]);
    // Gone from the trash is gone for good.
    let id = lib.delete("Math 2").unwrap();
    lib.purge(&id).unwrap();
    assert_eq!(
        fs::read_dir(lib.data_dir().join("trash")).unwrap().count(),
        0
    );
}

/// What a PDF's kept versions hold, newest first.
fn kept(lib: &Library, rel: &str) -> Vec<Vec<u8>> {
    let versions = lib.versions(rel).unwrap();
    versions
        .iter()
        .map(|v| fs::read(&v.file).unwrap())
        .collect()
}

#[test]
fn versions_that_cannot_move_keep_their_pdf_where_it_is() {
    let (_d, mut lib) = lib();
    lib.create_folder("", "Math").unwrap();
    for (name, first) in [("A", b"a1"), ("B", b"b1")] {
        let rel = lib.add_pdf("Math", name, first).unwrap();
        lib.save_pdf(&rel, b"later").unwrap();
    }
    let id = lib.delete("Math").unwrap();
    // A file where the versions would go.
    let (history, aside) = (lib.data.join("history"), lib.data.join("aside"));
    fs::rename(&history, &aside).unwrap();
    fs::write(&history, b"").unwrap();
    assert!(lib.restore(&id).is_err());
    assert!(!lib.abs("Math").exists());
    assert_eq!(lib.trash().unwrap().len(), 1);
    fs::remove_file(&history).unwrap();
    fs::rename(&aside, &history).unwrap();
    assert_eq!(lib.restore(&id).unwrap(), "Math");
    assert_eq!(kept(&lib, "Math/A.pdf"), [b"a1"]);
    assert_eq!(kept(&lib, "Math/B.pdf"), [b"b1"]);

    lib.create_folder("", "Other").unwrap();
    // Renaming and moving leave everything as it was, too. On Windows a folder replaces the file.
    if cfg!(unix) {
        let block = |rel: &str| {
            let at = lib.pdf_history(rel);
            fs::write(&at, b"").unwrap();
            at
        };
        let blocked = block("Math/C.pdf");
        assert!(lib.rename("Math/A.pdf", "C").is_err());
        fs::remove_file(blocked).unwrap();
        let blocked = block("Other/A.pdf");
        assert!(lib.move_to("Math/A.pdf", "Other", None).is_err());
        fs::remove_file(blocked).unwrap();
        assert_eq!(names(&lib, "Math"), ["A", "B"]);
        assert_eq!(kept(&lib, "Math/A.pdf"), [b"a1"]);
    }
    assert_eq!(
        lib.move_to("Math/A.pdf", "Other", None).unwrap(),
        "Other/A.pdf"
    );
    assert_eq!(kept(&lib, "Other/A.pdf"), [b"a1"]);
}

#[test]
fn a_part_that_cannot_move_takes_the_others_back() {
    let dir = tempfile::tempdir().unwrap();
    let at = |name: &str| dir.path().join(name);
    fs::write(at("a"), b"a").unwrap();
    fs::create_dir(at("b")).unwrap();
    fs::write(at("b/in"), b"b").unwrap();
    let parts = [
        (at("a"), at("a2")),
        (at("b"), at("b2")),
        (at("missing"), at("c")),
    ];
    assert!(move_all(&parts).is_err());
    assert_eq!(fs::read(at("a")).unwrap(), b"a");
    assert_eq!(fs::read(at("b/in")).unwrap(), b"b");
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
}

#[test]
fn a_rename_that_changes_only_case_replaces_nothing() {
    let (_d, mut lib) = lib();
    let page = lib
        .create_page("", "note", PageSettings::default())
        .unwrap();
    let before = fs::read(lib.page_file(&page)).unwrap();
    assert_eq!(lib.rename(&page, "Note").unwrap(), "Note");
    assert_eq!(names(&lib, ""), ["Note"]);
    assert_eq!(fs::read(lib.page_file("Note")).unwrap(), before);
    // Only where case tells names apart can both be there.
    if lib.exists("note") {
        return;
    }
    lib.create_page("", "note", PageSettings::default())
        .unwrap();
    assert!(lib.rename("note", "Note").is_err());
    assert_eq!(fs::read(lib.page_file("Note")).unwrap(), before);
    assert_eq!(names(&lib, ""), ["Note", "note"]);
    // Nor beside an entry of another kind.
    lib.add_pdf("", "Page", b"pdf").unwrap();
    lib.create_page("", "page", PageSettings::default())
        .unwrap();
    assert!(lib.rename("page", "Page").is_err());
    for name in ["Doc", "doc"] {
        lib.add_pdf("", name, name.as_bytes()).unwrap();
        let folder = lib.create_folder("", &format!("{name}s")).unwrap();
        lib.add_pdf(&folder, "Same", name.as_bytes()).unwrap();
    }
    assert!(lib.rename("doc.pdf", "Doc").is_err());
    assert!(lib.rename("docs", "Docs").is_err());
    assert_eq!(lib.read_pdf("Doc.pdf").unwrap(), b"Doc");
    assert_eq!(lib.read_pdf("Docs/Same.pdf").unwrap(), b"Doc");
}

#[test]
fn saving_a_pdf_keeps_the_previous_version() {
    let (_d, mut lib) = lib();
    let rel = lib.add_pdf("", "Doc", b"version 1").unwrap();
    lib.save_pdf(&rel, b"version 2").unwrap();
    assert_eq!(lib.read_pdf(&rel).unwrap(), b"version 2");
    let history = fs::read_dir(lib.data_dir().join("history"))
        .unwrap()
        .count();
    assert_eq!(history, 1);
}

#[test]
fn data_lives_outside_the_library() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("Notes");
    let app = dir.path().join("app");

    let lib = Library::open(&root, &app).unwrap();
    assert!(lib.data_dir().starts_with(&app));
    assert_eq!(
        fs::read_to_string(lib.data_dir().join("library.txt")).unwrap(),
        root.to_string_lossy()
    );

    lib.create_folder("", "Old").unwrap();
    lib.delete("Old").unwrap();
    assert!(
        lib.data_dir()
            .join("trash")
            .read_dir()
            .unwrap()
            .next()
            .is_some()
    );
    assert!(!root.join(".ductus").exists());
    // Another library has data of its own.
    let other = Library::open(dir.path().join("Other"), &app).unwrap();
    assert_ne!(other.data_dir(), lib.data_dir());
    assert!(other.favorites().is_empty());
}

#[test]
fn folder_colors_and_order_live_outside_the_library() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("Notes");
    let app = dir.path().join("app");
    fs::create_dir_all(root.join("Uni/Math")).unwrap();
    let lib = Library::open(&root, &app).unwrap();
    lib.set_color("Uni", Some(Rgba::rgb(0.1, 0.3, 0.8)))
        .unwrap();
    assert!(lib.folder_color("Uni").is_some());
    assert!(fs::read_dir(root.join("Uni")).unwrap().all(|e| {
        let name = e.unwrap().file_name();
        !name.to_string_lossy().starts_with('.')
    }));

    lib.create_folder("Uni", "Art").unwrap();
    lib.rename("Uni", "Study").unwrap();
    assert!(
        lib.folder_color("Study").is_some(),
        "the color follows a rename"
    );
    let reopened = Library::open(&root, &app).unwrap();
    assert!(reopened.folder_color("Study").is_some());
    reopened.delete("Study").unwrap();
    assert!(reopened.folder_color("Study").is_none());
    let mut leftovers = Vec::new();
    for entry in fs::read_dir(&root).unwrap() {
        leftovers.push(entry.unwrap().file_name());
    }
    assert!(
        leftovers.is_empty(),
        "the library holds only notes: {leftovers:?}"
    );
}

#[test]
fn trash_restores_entries_where_they_were() {
    let (_d, mut lib) = lib();
    lib.create_folder("", "Math").unwrap();
    lib.create_page("Math", "Limits", PageSettings::default())
        .unwrap();
    lib.create_page("Math", "Series", PageSettings::default())
        .unwrap();
    let pdf = lib.add_page_pdf("Math/Limits", b"pdf").unwrap();

    let id = lib.delete("Math/Limits").unwrap();
    let trash = lib.trash().unwrap();
    assert_eq!(
        trash.len(),
        1,
        "the attachments folder isn't an entry of its own"
    );
    assert_eq!(trash[0].id, id);
    assert_eq!(trash[0].original, "Math/Limits");
    assert_eq!(trash[0].kind, NodeKind::Page);

    assert_eq!(lib.restore(&id).unwrap(), "Math/Limits");
    assert!(lib.exists("Math/Limits"));
    assert_eq!(
        names(&lib, "Math"),
        ["Limits", "Series"],
        "back in its place"
    );
    assert_eq!(lib.read_page_pdf("Math/Limits", &pdf).unwrap(), b"pdf");
    assert!(lib.trash().unwrap().is_empty());

    // Its folder is gone and its name is taken again: both are dealt with.
    let id = lib.delete("Math/Limits").unwrap();
    lib.delete("Math").unwrap();
    lib.create_folder("", "Math").unwrap();
    lib.create_page("Math", "Limits", PageSettings::default())
        .unwrap();
    assert_eq!(lib.restore(&id).unwrap(), "Math/Limits 2");
}

#[test]
fn trash_purges_and_empties() {
    let (_d, mut lib) = lib();
    lib.create_page("", "Gone", PageSettings::default())
        .unwrap();
    let id = lib.delete("Gone").unwrap();
    lib.purge(&id).unwrap();
    assert!(lib.trash().unwrap().is_empty());
    // Only what is in the trash, and never a path.
    assert!(lib.purge("../../outside").is_err());

    lib.create_page("", "Old notes", PageSettings::default())
        .unwrap();
    lib.delete("Old notes").unwrap();
    lib.empty_trash().unwrap();
    assert!(lib.trash().unwrap().is_empty());
}

#[test]
fn earlier_versions_can_be_restored_or_copied() {
    let dir = tempfile::tempdir().unwrap();
    let mut lib = Library::with_policy(
        dir.path().join("Notes"),
        &dir.path().join("app"),
        HistoryPolicy {
            interval: Duration::ZERO,
            keep: 10,
            ..HistoryPolicy::default()
        },
    )
    .unwrap();
    let rel = lib
        .create_page("", "Page", PageSettings::default())
        .unwrap();
    let first = page_with_stroke("0123abcd");
    lib.save_page(&rel, &first).unwrap();
    std::thread::sleep(Duration::from_millis(2));
    let mut second = page_with_stroke("0123abcd");
    second.document = Document::new();
    lib.save_page(&rel, &second).unwrap();

    let versions = lib.versions(&rel).unwrap();
    assert!(versions.len() >= 2, "versions: {versions:?}");
    assert!(versions[0].saved >= versions[1].saved, "newest first");
    // The newest version is the page with the stroke.
    lib.restore_version(&rel, versions[0].saved).unwrap();
    assert_eq!(lib.load_page(&rel).unwrap().document.strokes().len(), 1);
    assert_eq!(
        lib.versions(&rel).unwrap().len(),
        versions.len() + 1,
        "undo is a version"
    );

    let copy = lib
        .copy_version(&rel, versions[0].saved, "Page (earlier)")
        .unwrap();
    assert_eq!(copy, "Page (earlier)");
    let copied = lib.load_page(&copy).unwrap();
    assert_eq!(copied.document.strokes().len(), 1);
    assert_ne!(copied.id, "page-id");
}

#[test]
fn a_library_moves_with_its_history_and_notebooks() {
    let dir = tempfile::tempdir().unwrap();
    let app = dir.path().join("app");
    let from = dir.path().join("Private/Ductus");
    let to = dir.path().join("Documents/Ductus");
    let mut lib = Library::open(&from, &app).unwrap();
    lib.create_folder("", "Physics").unwrap();
    lib.set_notebook("Physics", Some("Physik")).unwrap();
    lib.create_page("Physics", "Optics", PageSettings::default())
        .unwrap();
    lib.save_page("Physics/Optics", &page_with_stroke("0123abcd"))
        .unwrap();
    let trashed = lib.delete("Physics/Optics").unwrap();
    drop(lib);

    relocate_library(&from, &to, &app).unwrap();
    assert!(!from.exists(), "nothing is left behind");
    let lib = Library::open(&to, &app).unwrap();
    assert_eq!(lib.notebook_name("Physics").as_deref(), Some("Physik"));
    assert_eq!(lib.trash().unwrap()[0].id, trashed);
    assert_eq!(lib.restore(&trashed).unwrap(), "Physics/Optics");
}

#[test]
fn an_unreadable_data_file_is_kept_aside() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("folders.json");
    fs::write(&file, b"{ not json").unwrap();
    let read: Vec<String> = read_data(&file);
    assert!(read.is_empty());
    assert_eq!(
        fs::read(dir.path().join("folders.json.broken")).unwrap(),
        b"{ not json"
    );
    let missing: Vec<String> = read_data(&dir.path().join("none.json"));
    assert!(missing.is_empty());
    assert!(!dir.path().join("none.json.broken").exists());
}

#[test]
fn paths_never_lead_out_of_the_library() {
    let (_d, mut lib) = lib();
    lib.create_page("", "Page", PageSettings::default())
        .unwrap();
    for rel in ["..", "a/..", ".", "Page/../.."] {
        assert!(lib.delete(rel).is_err(), "{rel}");
        assert!(lib.rename(rel, "x").is_err(), "{rel}");
    }
    assert_eq!(lib.abs("../x"), lib.root().join("x"));
    assert!(lib.exists("Page"));
}

#[test]
fn a_pages_pdfs_stay_while_its_versions_need_them() {
    let (_d, mut lib) = lib();
    let rel = lib
        .create_pdf_page("", "Slides", b"first", vec![(300.0, 200.0)])
        .unwrap();
    let mut page = lib.load_page(&rel).unwrap();
    lib.keep_version(&rel).unwrap();
    page.pdf = Some(lib.add_page_pdf(&rel, b"second").unwrap());
    lib.save_page(&rel, &page).unwrap();
    let unused = lib.add_page_pdf(&rel, b"third").unwrap();
    let undone = lib.add_page_pdf(&rel, b"fourth").unwrap();
    lib.drop_unused_page_pdfs(&rel, std::slice::from_ref(&undone))
        .unwrap();
    assert!(lib.read_page_pdf(&rel, &unused).is_err());
    for (name, bytes) in [
        ("source.pdf", &b"first"[..]),
        (page.pdf.as_ref().unwrap(), b"second"),
        (&undone, b"fourth"),
    ] {
        assert_eq!(lib.read_page_pdf(&rel, name).unwrap(), bytes);
    }
    let saved = lib.versions(&rel).unwrap()[0].saved;
    lib.restore_version(&rel, saved).unwrap();
    assert_eq!(
        lib.load_page(&rel).unwrap().pdf.as_deref(),
        Some("source.pdf")
    );
}

#[test]
fn a_copied_page_has_a_history_of_its_own() {
    let (_dir, mut lib) = lib();
    lib.policy.interval = Duration::ZERO;
    lib.create_folder("", "A").unwrap();
    let page = lib
        .create_page("A", "Page", PageSettings::default())
        .unwrap();
    let id = lib.load_page(&page).unwrap().id;
    lib.save_page(&page, &page_with_stroke(&id)).unwrap();
    assert_eq!(lib.versions(&page).unwrap().len(), 1);

    // A file manager copies the id too.
    std::fs::copy(lib.page_file(&page), lib.page_file("A/Copy")).unwrap();
    assert_eq!(lib.versions("A/Copy").unwrap(), []);
    lib.save_page("A/Copy", &page_with_stroke(&id)).unwrap();
    lib.save_page("A/Copy", &page_with_stroke(&id)).unwrap();
    assert_eq!(lib.versions("A/Copy").unwrap().len(), 2);
    assert_eq!(lib.versions(&page).unwrap().len(), 1);

    // Both follow what happens to the pages, in Ductus and outside.
    let folder = lib.rename("A", "B").unwrap();
    assert_eq!(folder, "B");
    assert_eq!(lib.versions("B/Page").unwrap().len(), 1);
    assert_eq!(lib.versions("B/Copy").unwrap().len(), 2);
    std::fs::rename(lib.page_file("B/Page"), lib.page_file("B/Outside")).unwrap();
    assert_eq!(lib.versions("B/Outside").unwrap().len(), 1);

    // One in the trash keeps its history from another copy.
    let trashed = lib.delete("B/Outside").unwrap();
    std::fs::copy(lib.page_file("B/Copy"), lib.page_file("B/Third")).unwrap();
    assert_eq!(lib.versions("B/Third").unwrap(), []);
    let back = lib.restore(&trashed).unwrap();
    assert_eq!(lib.versions(&back).unwrap().len(), 1);
}

#[test]
fn a_page_copied_without_its_pdf_gets_it_from_the_original() {
    let (_dir, mut lib) = lib();
    let page = lib
        .create_pdf_page("", "Lecture", b"%PDF", vec![(100.0, 100.0)])
        .unwrap();
    let pdf = lib.load_page(&page).unwrap().pdf.unwrap();
    std::fs::copy(lib.page_file(&page), lib.page_file("Copy")).unwrap();
    assert_eq!(lib.read_page_pdf("Copy", &pdf).unwrap(), b"%PDF");
    // Its own from now on.
    lib.delete(&page).unwrap();
    assert_eq!(lib.read_page_pdf("Copy", &pdf).unwrap(), b"%PDF");

    std::fs::remove_dir_all(lib.assets_dir("Copy")).unwrap();
    let error = lib.read_page_pdf("Copy", &pdf).unwrap_err().to_string();
    assert!(error.contains("Copy.assets"), "{error}");
}
