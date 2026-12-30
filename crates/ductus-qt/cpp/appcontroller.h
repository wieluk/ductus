// Include guards: the build reaches headers through two include paths.
#ifndef DUCTUS_APPCONTROLLER_H
#define DUCTUS_APPCONTROLLER_H

#include <functional>
#include <optional>
#include <QDateTime>
#include <QElapsedTimer>
#include <QFont>
#include <QFileSystemWatcher>
#include <QPointer>
#include <QSet>
#include <QTimer>
#include <QWindow>
#include <QtQml/qqmlregistration.h>

#include "ductus-qt/cpp/inkcanvas.h"
#include "ductus-qt/cpp/notebookmodel.h"
#include "ductus-qt/cpp/soundnotes.h"
#include "rust/cxx.h"

struct LibraryHandle;
struct SearchHit;
struct SearchHandle;
struct RecognitionHandle;
struct ConvertHandle;
struct ImportHandle;
class QPrinter;

class AppController : public QObject
{
    Q_OBJECT
    QML_ELEMENT
    QML_SINGLETON

    Q_PROPERTY(QString libraryPath READ libraryPath NOTIFY libraryChanged)
    Q_PROPERTY(QString libraryDisplayPath READ libraryDisplayPath NOTIFY libraryChanged)
    Q_PROPERTY(bool canChooseLibrary READ canChooseLibrary CONSTANT)
    /// Android: the notes are in the app's own folder, which uninstalling removes.
    Q_PROPERTY(bool notesInsideApp READ notesInsideApp NOTIFY libraryChanged)
    /// Draw without the graphics card; takes effect the next time Ductus starts.
    Q_PROPERTY(bool softwareRendering READ softwareRendering WRITE setSoftwareRendering NOTIFY softwareRenderingChanged)
    Q_PROPERTY(NotebookModel *tree READ tree CONSTANT)
    Q_PROPERTY(QString currentPage READ currentPage NOTIFY currentPageChanged)
    Q_PROPERTY(QString currentTitle READ currentTitle NOTIFY currentPageChanged)
    /// The pages open as tabs in the title bar, in order; the current one among them.
    Q_PROPERTY(QStringList openPages READ openPages NOTIFY openPagesChanged)
    /// The tab a single click reuses, until the page is kept or written on; "" for none.
    Q_PROPERTY(QString previewPage READ previewPage NOTIFY openPagesChanged)
    /// Side by side: the canvas of the half that isn't active, its tabs, page and preview.
    Q_PROPERTY(InkCanvas *otherCanvas READ otherCanvas WRITE setOtherCanvas NOTIFY canvasChanged)
    Q_PROPERTY(QStringList otherPages READ otherPages NOTIFY openPagesChanged)
    Q_PROPERTY(QString otherPage READ otherPage NOTIFY openPagesChanged)
    Q_PROPERTY(QString otherPreview READ otherPreview NOTIFY openPagesChanged)
    Q_PROPERTY(InkCanvas *canvas READ canvas WRITE setCanvas NOTIFY canvasChanged)
    Q_PROPERTY(QString pdfProblem READ pdfProblem CONSTANT)
    /// The shown view's: 1 notes, 2 PDFs, 4 other files, 8 hide folders without those.
    Q_PROPERTY(int treeFilter READ treeFilter WRITE setTreeFilter NOTIFY treeViewChanged)
    Q_PROPERTY(bool canShare READ canShare CONSTANT)
    Q_PROPERTY(bool canChooseDefaultApp READ canChooseDefaultApp CONSTANT)
    Q_PROPERTY(int defaultTreeFilter READ defaultTreeFilter NOTIFY treeViewChanged)
    Q_PROPERTY(bool indexing READ indexing NOTIFY indexStatusChanged)
    Q_PROPERTY(QString indexStatus READ indexStatus NOTIFY indexStatusChanged)
    Q_PROPERTY(QString recognitionStatus READ recognitionStatus NOTIFY recognitionStatusChanged)
    /// Selected handwriting is being turned into text or a formula.
    Q_PROPERTY(bool converting READ converting NOTIFY convertingChanged)
    /// Recordings made while writing, and playing them.
    Q_PROPERTY(SoundNotes *sound READ sound CONSTANT)
    Q_PROPERTY(bool importing READ importing NOTIFY importingChanged)
    Q_PROPERTY(bool notebookView READ notebookView WRITE setNotebookView NOTIFY treeViewChanged)
    /// While the pointer is over the sidebar, Recent keeps its order so rows don't move under it.
    Q_PROPERTY(bool holdRecent READ holdRecent WRITE setHoldRecent NOTIFY holdRecentChanged)
    /// The shown view's: a folder under Folders, a notebook under Notebooks; "" for everything.
    Q_PROPERTY(QString treeFocus READ treeFocus WRITE setTreeFocus NOTIFY treeViewChanged)
    /// Milliseconds after the last edit; 0 saves only on Ctrl+S, page switches and quitting.
    Q_PROPERTY(int autosaveDelay READ autosaveDelay WRITE setAutosaveDelay NOTIFY autosaveDelayChanged)
    Q_PROPERTY(bool unsaved READ unsaved NOTIFY unsavedChanged)
    /// A page shown couldn't be written, and still isn't.
    Q_PROPERTY(bool saveFailed READ saveFailed NOTIFY saveFailedChanged)

public:
    struct View { double zoom, x, y; };

    explicit AppController(QObject *parent = nullptr);
    ~AppController() override;

    QString libraryPath() const;
    QString libraryDisplayPath() const;
    /// Why a page, folder or notebook can't have this name, or "" when it can (or is still empty).
    /// The same rules as the library's, which works on every system's file names.
    Q_INVOKABLE QString nameProblem(const QString &name) const;
    /// Android's Back on the first screen: the app goes to the background.
    Q_INVOKABLE void moveToBack();
    NotebookModel *tree() { return &m_tree; }
    QString currentPage() const;
    QString currentTitle() const;
    QStringList openPages() const { return m_active.tabs; }
    QString previewPage() const { return m_active.preview; }
    InkCanvas *otherCanvas() const { return m_other.canvas; }
    void setOtherCanvas(InkCanvas *canvas);
    QStringList otherPages() const { return m_other.tabs; }
    QString otherPage() const;
    QString otherPreview() const { return m_other.preview; }
    bool holdRecent() const { return m_holdRecent; }
    void setHoldRecent(bool hold);
    InkCanvas *canvas() const { return m_active.canvas; }
    QString pdfProblem() const;
    bool indexing() const { return m_indexing; }
    QString recognitionStatus() const { return m_recognitionStatus; }
    bool converting() const { return m_converting; }
    bool importing() const { return m_importing; }
    SoundNotes *sound() const { return m_sound; }
    QString indexStatus() const { return m_indexStatus; }
    int treeFilter() const { return m_notebookView ? m_notebookFilter : m_treeFilter; }
    bool canShare() const;
    /// Installed on Windows, so that its settings list Ductus.
    bool canChooseDefaultApp() const;
    int defaultTreeFilter() const { return DefaultTreeFilter; }
    void setTreeFilter(int flags);
    bool notebookView() const { return m_notebookView; }
    void setNotebookView(bool on);
    QString treeFocus() const { return m_notebookView ? m_notebookFocus : m_folderFocus; }
    void setTreeFocus(const QString &folder);
    int autosaveDelay() const { return m_saveTimer.interval(); }
    void setAutosaveDelay(int ms);
    bool unsaved() const { return m_active.dirty; }
    bool saveFailed() const { return !m_active.saveError.isEmpty() || !m_other.saveError.isEmpty(); }
    void setCanvas(InkCanvas *canvas);

    Q_INVOKABLE void openLibrary(const QString &pathOrUrl);
    bool canChooseLibrary() const;
    bool notesInsideApp() const;
    bool softwareRendering() const;
    void setSoftwareRendering(bool on);
    /// Asked once on Android: may the notes go to Documents?
    Q_INVOKABLE bool storageQuestionPending() const;
    Q_INVOKABLE void storageQuestionAnswered();
    /// Moves the notes to Documents/Ductus, asking for access first where needed.
    Q_INVOKABLE void useSharedStorage();
    /// In the preview tab, or the page's own tab when it has one.
    Q_INVOKABLE void openPage(const QString &path);
    Q_INVOKABLE void openInNewTab(const QString &path);
    /// A preview tab stays open as a normal one.
    Q_INVOKABLE void keepTab(const QString &path);
    /// Into the half with that canvas, from the other one or the sidebar.
    Q_INVOKABLE void moveTab(const QString &path, InkCanvas *to);
    /// In the half beside the active one, which splits the view.
    Q_INVOKABLE void openBeside(const QString &path);
    Q_INVOKABLE void closeTab(const QString &path);
    /// The tab `delta` places to the right, wrapping around.
    Q_INVOKABLE void switchTab(int delta);
    /// In a new folder named `name` (its first page opens), or `location` itself.
    Q_INVOKABLE QString addNotebook(const QString &location, const QString &name, bool ownFolder);
    /// A page in `folder` (a notebook or one of its sections), which opens.
    Q_INVOKABLE QString addPage(const QString &folder, const QString &name, const QVariantMap &paper = {});
    /// The paper a new page gets, as {kind, landscape, pattern}: the default, or like the open page's.
    Q_INVOKABLE QVariantMap newPagePaper() const;
    /// Beside the open page, else the Inbox.
    Q_INVOKABLE QString defaultPageFolder() const;
    /// Where a new notebook goes unless the user picks another place.
    Q_INVOKABLE QString defaultNotebookLocation() const;
    /// A folder as "Library › Notebook › Section", notebooks under their names.
    Q_INVOKABLE QString placeLabel(const QString &folder) const;
    /// Every notebook as {path, name}, in the user's order.
    Q_INVOKABLE QVariantList notebookList() const;
    /// Notebooks and sections as {path, name}, the Inbox first.
    Q_INVOKABLE QVariantList pageTargets() const;
    /// {name, path, notebook} of each folder in `folder`.
    Q_INVOKABLE QVariantList subfolders(const QString &folder) const;
    /// "" makes the folder a plain folder again.
    Q_INVOKABLE void setNotebook(const QString &folder, const QString &name);
    Q_INVOKABLE QString notebookName(const QString &folder) const;
    /// The notebook a page or folder belongs to, or "".
    QString notebookOf(const QString &path) const;
    /// A section starts with a page and is called that.
    Q_INVOKABLE QString newFolder(const QString &parent, bool section = false);
    /// The folder's name, or the library's for "".
    Q_INVOKABLE QString displayName(const QString &path) const;
    Q_INVOKABLE void showInNotebooks(const QString &path);
    /// History and trash of the open library, in the app's data folder.
    Q_INVOKABLE void showLibraryData();
    /// The app's own data on this device: each library's history and trash, and the models.
    static QString dataDir();
    Q_INVOKABLE QString rename(const QString &path, const QString &name);
    /// Returns the new path, or "" when nothing moved.
    Q_INVOKABLE QString moveTo(const QString &path, const QString &parent);
    /// `trashed` follows, for Undo.
    Q_INVOKABLE void remove(const QString &path);
    /// What `path` is a sync tool's conflict copy of, or "" if that is gone.
    Q_INVOKABLE QString conflictOriginal(const QString &path) const;
    /// Opens the original and its conflict copy side by side.
    Q_INVOKABLE void compareConflict(const QString &copy);
    /// The copy takes the original's place, which stays among its versions.
    Q_INVOKABLE bool keepConflictCopy(const QString &copy);
    /// The original gets what only the copy has; the copy goes to the trash.
    Q_INVOKABLE bool combineConflict(const QString &copy);
    /// Newest first: id, name, location, kind, deleted (a date).
    Q_INVOKABLE QVariantList trashRows();
    Q_INVOKABLE QString restoreFromTrash(const QString &id);
    Q_INVOKABLE void purgeFromTrash(const QString &id);
    Q_INVOKABLE void emptyTrash();
    /// Earlier versions of a page or PDF, newest first: saved (ms), date.
    Q_INVOKABLE QVariantList pageVersions(const QString &path);
    Q_INVOKABLE bool restoreVersion(const QString &path, double saved);
    /// A copy beside the original, which opens.
    Q_INVOKABLE QString copyVersion(const QString &path, double saved);
    Q_INVOKABLE void setColor(const QString &path, const QString &color);
    Q_INVOKABLE void toggleExpanded(const QString &path);
    /// `delta`: -1 up, +1 down.
    Q_INVOKABLE void moveBy(const QString &path, int delta);
    /// Takes the place of `target`, a sibling.
    Q_INVOKABLE void moveBeside(const QString &path, const QString &target);
    /// 1: up possible, 2: down possible.
    Q_INVOKABLE int moveOptions(const QString &path) const;
    Q_INVOKABLE static bool isPdf(const QString &path);
    Q_INVOKABLE QString parentOf(const QString &path) const;
    /// Shows `path` in the sidebar: under Notebooks when it is in one, else under Folders.
    Q_INVOKABLE void locate(const QString &path);
    Q_INVOKABLE void collapseAll();
    Q_INVOKABLE void clearRecent();
    /// Every folder the sidebar shows, all the way down.
    Q_INVOKABLE void expandAll();
    /// Ctrl+S: a text box being typed in is saved too and stays open.
    /// `tell` says so once it is written.
    Q_INVOKABLE void save(bool tell = false);
    /// Asks what to do about the page that couldn't be saved.
    Q_INVOKABLE void showSaveProblem();
    void saveNow();
    /// Saves both halves; false when one can't be saved, which is then the active one.
    Q_INVOKABLE bool prepareClose();
    /// Back to the page as it is on disk; one that is gone closes.
    Q_INVOKABLE void discardChanges();
    /// Closes the current tab; the one beside it opens.
    Q_INVOKABLE void closePage();
    /// A blank page after the PDF page in the middle of the view.
    Q_INVOKABLE void insertBlankPage();
    /// The PDF's pages in a new order: { from, turns, blank } each, where `turns` are clockwise
    /// quarter turns and a blank page is as large as page `from`. Pages left out are deleted.
    Q_INVOKABLE bool arrangePages(InkCanvas *canvas, const QVariantList &pages);
    /// Adds a PDF's pages after a page of the open one.
    Q_INVOKABLE bool insertPdfPages(InkCanvas *canvas, const QString &fileOrUrl, int after);
    Q_INVOKABLE QString importPdf(const QString &fileOrUrl, bool annotate, const QString &folder);
    /// Xournal++, Rnote and OneNote files or a folder of them, read in the background.
    /// Reads the file, then asks where to save it (importReady).
    Q_INVOKABLE void importNotes(const QString &fileOrUrl);
    /// Saves what importNotes read into `folder` as `name`.
    Q_INVOKABLE void finishImport(const QString &folder, const QString &name);
    Q_INVOKABLE void cancelImport();
    Q_INVOKABLE QString uniqueName(const QString &folder, const QString &name) const;
    Q_INVOKABLE bool exportPdf(const QString &fileOrUrl);
    /// How many pages the open page has when exported.
    Q_INVOKABLE int exportedPages();
    /// Saves one exported page as a PNG, or with `sheet` -1 all of them, numbered.
    Q_INVOKABLE bool exportPicture(const QString &fileOrUrl, int sheet);
    /// Android: sends the open page to another app, as a PDF or the page in view as a picture.
    Q_INVOKABLE void sharePage(bool asPdf);
    /// Every page of a notebook, section or folder in one PDF.
    Q_INVOKABLE bool exportFolder(const QString &folder, const QString &fileOrUrl);
    /// A file's name for the user, also of an Android content:// link.
    Q_INVOKABLE QString fileName(const QString &fileOrUrl) const;
    /// Windows' settings, where the user makes Ductus the program for PDFs; apps can't do that themselves.
    Q_INVOKABLE void openDefaultApps();
    /// "pdf" for a PDF from outside the library: it needs the import choice.
    Q_INVOKABLE QString openFile(const QString &fileOrUrl);
    /// Programs and scripts are opened only once `confirmed`: a synced library may hold any file.
    Q_INVOKABLE void openExternally(const QString &path, bool confirmed = false);
    Q_INVOKABLE void showInFolder(const QString &path);
    Q_INVOKABLE void setPinned(const QString &path, bool pinned);
    Q_INVOKABLE void reveal(const QString &path);
    Q_INVOKABLE void print();
    /// Without a dialog, for tests.
    Q_INVOKABLE bool printToFile(const QString &fileOrUrl);
    Q_INVOKABLE void takeScreenshot();
    /// Into or out of full screen, back to a maximized window if it was one.
    Q_INVOKABLE static void setFullScreen(QWindow *window, bool fullScreen, bool maximized);
    /// `scope`: "all", "names", "todos" (open checklist items, all without a query) or "page" (the open page).
    Q_INVOKABLE QVariantList search(const QString &query, const QString &scope, int limit = 50);
    Q_INVOKABLE void openSearchHit(const QVariantMap &hit);
    /// The tags starting with this, with how many pages have them: {tag, pages}.
    Q_INVOKABLE QVariantList tags(const QString &start, bool onPage);
    /// Pages and PDFs to link to; all of them for "".
    Q_INVOKABLE QVariantList pagesNamed(const QString &query);
    /// How many pages a PDF in the library has; 0 when it can't be read.
    Q_INVOKABLE int pdfPages(const QString &path) const;
    /// `sheet` of a PDF, or -1.
    Q_INVOKABLE QString linkUrl(const QString &page, const QString &target, int sheet) const;
    /// The links in a text box on `page` whose page is gone.
    Q_INVOKABLE QStringList missingLinks(const QString &page, const QString &markdown) const;
    /// Opens the page a link on `page` leads to; web addresses are asked about first.
    Q_INVOKABLE void followLink(const QString &page, const QString &url);
    Q_INVOKABLE void openWebLink(const QString &url);
    Q_INVOKABLE void recognizeNow();
    /// Reads scanned PDF pages for search as the settings say; again after they or the models change.
    Q_INVOKABLE void readScans();
    /// Selected handwriting to "text" or "math", or the whole page to text ("page").
    Q_INVOKABLE void convertSelection(const QString &kind);

Q_SIGNALS:
    void libraryChanged();
    void currentPageChanged();
    void openPagesChanged();
    void holdRecentChanged();
    void canvasChanged();
    void errorOccurred(const QString &message);
    /// The active page can't be saved, so what was asked for didn't happen.
    void saveBlocked(const QString &page, const QString &reason);
    /// A file to open from outside: the command line, another start of Ductus, or an Android intent.
    void openRequested(const QString &fileOrUrl);
    void pagesDeleted(InkCanvas *canvas, int count);
    void notice(const QString &message);
    void softwareRenderingChanged();
    /// Something went to the trash; `trashId` brings it back.
    void trashed(const QString &name, const QString &trashId);
    void renameRequested(const QString &path);
    void treeViewChanged();
    void autosaveDelayChanged();
    void unsavedChanged();
    void saveFailedChanged();
    /// Restored or deleted for good; "" for everything.
    void trashGone(const QString &id);
    void revealRequested(const QString &path);
    void openProgramRequested(const QString &path, const QString &name);
    void webLinkRequested(const QString &url);
    void linkInTrash(const QString &name, const QString &trashId);
    void screenshotTaken(const QString &file);
    void indexStatusChanged();
    void recognitionStatusChanged();
    void convertingChanged();
    void importingChanged();
    /// A file was read; `kind` is "notebook", "section", "page" or "file".
    void importReady(const QString &kind, const QString &name, int pages, int sections,
                     const QString &location);
    /// A built-in model has to be downloaded first.
    void modelsNeeded(const QString &id);
    void screenshotCancelled();
    void screenshotFailed(const QString &message);

private Q_SLOTS:
    void onScreenshotResponse(uint response, const QVariantMap &results);

private:
    /// It works on the open library and pages.
    friend class SoundNotes;
    /// Notes and PDFs.
    static constexpr int DefaultTreeFilter = 3;
    /// One half of a split view.
    struct Pane {
        QPointer<InkCanvas> canvas;
        QStringList tabs;
        /// The tab a single click reuses.
        QString preview;
        /// Where each tab was scrolled to, kept while it is open.
        QHash<QString, View> views;
        quint64 savedRevision = 0;
        bool dirty = false;
        /// Why it couldn't be saved; empty again once it is.
        QString saveError;
    };
    bool attempt(const std::function<void()> &action);
    /// The call's result, or an empty one after showing its error.
    template <typename Call>
    auto resultOf(Call call);
    LibraryHandle &library() { return **m_library; }
    const LibraryHandle &library() const { return **m_library; }
    /// Empties the canvas after the open page went away.
    void unloadPage();
    static void empty(Pane &pane);
    /// Loads a half's page again, scrolled as it is.
    bool reload(Pane &pane, const QString &page);
    QString pageFile(const QString &page) const;
    bool isFolder(const QString &path) const;
    /// A local copy of the file to read, or "" after saying it can't be read.
    QString readableOrError(const QString &fileOrUrl);
    /// The exported pages from `first` to `last` as PNG files, named by `target`.
    bool writePictures(int first, int last, const std::function<QString(int)> &target);
    /// Puts an exported PDF where the user asked, or says it couldn't.
    bool deliverPdf(const QString &written, const QString &fileOrUrl);
    void moveToSharedStorage();
    /// Among the notebooks of the Notebooks view, which have an order of their own.
    bool inNotebookList(const QString &path) const;
    /// The siblings `path` moves among.
    QStringList moveSiblings(const QString &path) const;
    /// The page to show once the open one goes with `path`.
    QString neighbourOf(const QString &path) const;
    /// A page's or folder's name in the sidebar.
    QString shownName(const QString &path) const;
    /// Renames or moves `path`; tabs, links and open folders follow.
    QString relocate(const QString &path, const std::function<rust::String()> &move);
    void refreshTree();
    void rewatch();
    /// Also takes over what changed while the files were not watched.
    void renewWatch();
    void onCanvasEdited();
    void onFileChanged(const QString &file);
    void expand(const QString &folder);
    /// Opens the folders `path` is in.
    void expandTo(const QString &path);
    void storeExpanded();
    /// The starter page it created in an empty library, else "".
    QString ensureStarterContent();
    /// Each library reopens its tabs, in both halves of a split.
    void storePanes();
    void hookCanvas(InkCanvas *canvas);
    void showPage(const QString &path, bool newTab);
    /// Stores the tabs for this library.
    void setOpenPages(const QStringList &pages);
    /// Tabs, their views and open folders follow `from` (a page or a folder) to `to`.
    void followMove(const QString &from, const QString &to);
    /// `path` once `from` became `to`.
    static QString moved(const QString &path, const QString &from, const QString &to);
    QString inboxFolder() const;
    /// The Inbox appears with the first thing put in it.
    bool ensureFolder(const QString &folder);
    static bool inside(const QString &path, const QString &folder);
    void clearFocus(bool folders, bool notebooks);
    QString createPage(const QString &parent, const QString &baseName = {}, const QVariantMap &paper = {});
    bool paintPages(QPrinter &printer);
    /// The text boxes laid out as a PDF: for an export, or for a PDF written on directly.
    QByteArray textForExport(const CanvasEngine &engine);
    QByteArray textInPlace(const CanvasEngine &engine);
    QByteArray layOutText(const CanvasEngine &engine, bool inPlace);
    QVariantList hitRows(const rust::Vec<SearchHit> &hits) const;
    rust::Vec<rust::String> linkedPages(const QString &path);
    void relinkPages(const rust::Vec<rust::String> &pages, const QString &from, const QString &to);
    /// That canvas's half of a split view becomes the one the ribbon, pen bar and keys act on.
    void activate(InkCanvas *canvas);

protected:
    /// Input anywhere in the app holds back recognition for a moment.
    bool eventFilter(QObject *watched, QEvent *event) override;

private:
    std::optional<rust::Box<LibraryHandle>> m_library;
    std::optional<rust::Box<SearchHandle>> m_search;
    QTimer m_indexTimer;
    bool m_indexing = false;
    QString m_indexStatus;
    void refreshIndex();
    void pollIndex();
    rust::Box<RecognitionHandle> m_recognizer;
    QTimer m_recognizeTimer;
    QTimer m_recognitionPoll;
    QElapsedTimer m_lastInput;
    QString m_recognitionStatus;
    /// "off", "builtin" or "fixed:<text>" (tests).
    QString recognizerKind() const;
    /// A model the chosen handwriting languages need but that isn't downloaded, or "".
    QString missingTextModel() const;
    void pollConversion();
    void pollImport();
    rust::Box<ImportHandle> m_importer;
    QTimer m_importPoll;
    bool m_importing = false;
    rust::Box<ConvertHandle> m_converter;
    QTimer m_convertPoll;
    bool m_converting = false;
    bool m_convertMath = false;
    QPointer<InkCanvas> m_conversionCanvas;
    quint64 m_conversionGeneration = 0;
    quint64 m_conversionRevision = 0;
    QString m_conversionSelection;
    void recognizeOpenPage();
    void pollRecognition();
    void setRecognitionStatus(const QString &status);
    SoundNotes *m_sound;
    NotebookModel m_tree;
    QSet<QString> m_expanded;
    int m_treeFilter = DefaultTreeFilter;
    int m_notebookFilter = DefaultTreeFilter;
    /// Shown whatever the filter, until it changes.
    QString m_keepVisible;
    bool m_awaitingSnip = false;
    bool m_awaitingShared = false;
    QString m_screenshotRequest;
    bool m_notebookView = false;
    QString m_folderFocus;
    QString m_notebookFocus;
    /// The canvas QML set first: the left half, so a split comes back on the same sides.
    QPointer<InkCanvas> m_first;
    bool m_holdRecent = false;
    /// Pages opened while Recent was held, oldest first.
    QStringList m_heldRecent;
    /// The half the ribbon, pen bar and keys act on; `activate` trades it with the other.
    Pane m_active;
    Pane m_other;
    /// Read handwriting not yet saved: a cache, so it is saved once a batch is read, not per line.
    bool m_recognitionUnsaved = false;
    void setDirty(bool dirty);
    QTimer m_saveTimer;
    /// Writing without a pause restarts m_saveTimer over and over; this one keeps its time.
    QTimer m_checkpointTimer;
    QTimer m_refreshTimer;
    QFileSystemWatcher m_watcher;
    void queueSave();
    /// Saves the page and waits; false, with `saveBlocked`, when it can't be saved.
    bool flushPage();
    bool changePages(const std::function<void()> &change, bool stepped = false);
    void stepPages(InkCanvas *canvas, bool redo);
    void updatePageSteps();
    QTimer m_retryTimer;
    /// Say that the page is saved once it is.
    bool m_tellSaved = false;
    void setSaveError(Pane &pane, const QString &error);
    /// While pages are written on the saving thread.
    QTimer m_savePoll;
    void pollSaves();
    /// Waits for pages being written, e.g. before their files are read.
    void finishSaves();
};

#endif
