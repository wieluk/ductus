use super::*;
use ductus_core::{Command, History, InkPoint, Rgba, Stroke, StrokeStyle};

fn lib() -> (tempfile::TempDir, Library) {
    let dir = tempfile::tempdir().unwrap();
    let lib = Library::open(dir.path().join("Notes"), &dir.path().join("app")).unwrap();
    (dir, lib)
}

fn names(node: &Node) -> Vec<&str> {
    node.children.iter().map(|n| n.name.as_str()).collect()
}

fn find<'a>(node: &'a Node, path: &str) -> &'a Node {
    if node.path == path {
        return node;
    }
    node.children
        .iter()
        .find(|c| path == c.path || path.starts_with(&format!("{}/", c.path)))
        .map(|c| find(c, path))
        .unwrap_or_else(|| panic!("{path} not found"))
}

fn page_with_stroke(id: &str) -> PageFile {
    let mut doc = Document::new();
    let mut history = History::new();
    let stroke = Stroke {
        id: doc.alloc_id(),
        style: StrokeStyle::default(),
        points: vec![InkPoint {
            x: 10.0,
            y: 10.0,
            pressure: 0.5,
            tilt_x: 0.0,
            tilt_y: 0.0,
            t: 0,
        }],
    };
    history.apply(&mut doc, Command::AddStroke(stroke));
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

    let tree = lib.tree().unwrap();
    assert_eq!(
        names(&tree),
        ["Physics", "Math"],
        "creation order, not alphabetical"
    );
    let analysis = find(&tree, "Math/Analysis");
    assert_eq!(names(analysis), ["Limits", "Derivatives"]);
    assert_eq!(analysis.children[0].kind, NodeKind::Page);
    assert_eq!(analysis.children[0].path, "Math/Analysis/Limits");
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
    let tree = lib.tree().unwrap();
    assert_eq!(names(&tree), ["A", "Bee", "C"]);
    assert_eq!(names(find(&tree, "Bee")), ["Page"]);

    assert_eq!(lib.rename("Bee/Page", "Renamed").unwrap(), "Bee/Renamed");
    assert!(lib.load_page("Bee/Renamed").is_ok());

    // Dots in a name are part of it, not an extension.
    let dated = lib.rename("Bee/Renamed", "18.05.2026").unwrap();
    let page = lib.load_page(&dated).unwrap();
    lib.save_page(&dated, &page).unwrap();
    assert_eq!(names(find(&lib.tree().unwrap(), "Bee")), ["18.05.2026"]);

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
    assert!(lib.tree().unwrap().children.is_empty());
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
    assert_eq!(
        names(find(&lib.tree().unwrap(), "Math")),
        ["Three", "One", "Two"]
    );
    lib.create_page("Physics", "Waves", PageSettings::default())
        .unwrap();
    assert_eq!(
        lib.move_to("Math/One", "Physics", Some(0)).unwrap(),
        "Physics/One"
    );
    let tree = lib.tree().unwrap();
    assert_eq!(names(find(&tree, "Math")), ["Three", "Two"]);
    assert_eq!(names(find(&tree, "Physics")), ["One", "Waves"]);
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
    let tree = lib.tree().unwrap();
    let flagged: Vec<_> = tree
        .children
        .iter()
        .filter(|n| n.conflict)
        .map(|n| &n.name)
        .collect();
    assert_eq!(flagged.len(), 2);
    assert!(
        !tree
            .children
            .iter()
            .find(|n| n.name == "Page")
            .unwrap()
            .conflict
    );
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
    let tree = lib.tree().unwrap();
    assert_eq!(
        names(find(&tree, "Math")),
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

impl Library {
    fn tree(&self) -> Result<Node, Error> {
        let name = self
            .root
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        Ok(Node {
            name,
            path: String::new(),
            kind: NodeKind::Folder,
            color: None,
            conflict: false,
            children: self.scan("", true)?,
        })
    }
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
