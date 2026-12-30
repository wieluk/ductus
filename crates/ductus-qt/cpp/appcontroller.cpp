#include "ductus-qt/cpp/appcontroller.h"
#include "ductus-qt/cpp/rustconv.h"
#include "ductus-qt/cpp/app.h"
#include "ductus-qt/cpp/platformfiles.h"
#include "ductus-qt/cpp/inkcanvas.h"
#include "ductus-qt/cpp/models.h"
#include "ductus-qt/cpp/textpainter.h"
#include "ductus-qt/src/ffi.cxxqt.h"

#include <QAbstractTextDocumentLayout>
#include <QBuffer>
#include <QClipboard>
#include <QDesktopServices>
#include <QRandomGenerator>
#include <QTemporaryDir>
#include <QTemporaryFile>
#if defined(Q_OS_LINUX) && !defined(Q_OS_ANDROID)
#include <QDBusConnection>
#include <QDBusMessage>
#include <QDBusPendingCallWatcher>
#include <QDBusPendingReply>
#endif
#include <QPdfWriter>
#include <QTextDocument>
#include <QDir>
#include <QFileInfo>
#include <QGuiApplication>
#include <QImage>
#include <QPainter>
#ifndef DUCTUS_NO_PRINTING
#include <QPrintDialog>
#include <QPrinter>
#endif
#include <QRegularExpression>
#include <QScopeGuard>
#include <QSettings>
#include <QStandardPaths>
#include <QUrl>

#include <algorithm>
#include <utility>

using namespace Qt::StringLiterals;

namespace {
QString defaultLibraryPath()
{
    // Tests and portable setups can point the app elsewhere.
    const QString env = qEnvironmentVariable("DUCTUS_LIBRARY");
    if (!env.isEmpty())
        return env;
    if (!PlatformFiles::canChooseLibrary())
        return PlatformFiles::sharedLibraryPath();
    const QString saved = QSettings().value(u"library/path"_s).toString();
    if (!saved.isEmpty())
        return saved;
    // On Android, notes stay inside the app until it may use shared storage.
    return PlatformFiles::hasSharedAccess() ? PlatformFiles::sharedLibraryPath()
                                            : PlatformFiles::privateLibraryPath();
}

/// What a library's settings are saved under.
QString settingsKey(const QString &libraryPath)
{
    return PlatformFiles::canChooseLibrary() ? libraryPath : u"library"_s;
}

AppController::View viewOf(const CanvasEngine &engine)
{
    return {engine.zoom(), engine.offset_x(), engine.offset_y()};
}

/// Android and iOS end apps in the background without notice.
#if defined(Q_OS_ANDROID) || defined(Q_OS_IOS)
constexpr bool LeavesInBackground = true;
#else
constexpr bool LeavesInBackground = false;
#endif

/// Handwriting is read with about this share of the processor.
void applyProcessorShare()
{
    set_processor_share(QSettings().value(u"hwr/processor"_s, 50).toUInt());
}

QVariantList placeRows(const rust::Vec<PlaceRow> &places)
{
    QVariantList out;
    for (const PlaceRow &place : places)
        out.append(QVariantMap{{u"path"_s, toQ(place.path)},
                               {u"name"_s, toQ(place.name)},
                               {u"notebook"_s, toQ(place.notebook)}});
    return out;
}

}

AppController::AppController(QObject *parent)
    : QObject(parent)
    , m_recognizer(open_recognizer())
    , m_importer(open_importer())
    , m_converter(open_converter())
    , m_sound(new SoundNotes(this))
{
    const QSettings settings;
    const QStringList expanded = settings.value(u"tree/expanded"_s).toStringList();
    m_expanded = QSet<QString>(expanded.begin(), expanded.end());
    m_treeFilter = settings.value(u"tree/filter"_s, DefaultTreeFilter).toInt();
    m_notebookFilter = settings.value(u"tree/notebookFilter"_s, DefaultTreeFilter).toInt();
    m_notebookView = settings.value(u"tree/notebooks"_s, true).toBool();
    m_folderFocus = settings.value(u"tree/focus"_s).toString();
    m_notebookFocus = settings.value(u"tree/notebookFocus"_s).toString();

    m_saveTimer.setSingleShot(true);
    m_saveTimer.setInterval(settings.value(u"saving/delay"_s, 1500).toInt());
    connect(&m_saveTimer, &QTimer::timeout, this, &AppController::queueSave);
    m_checkpointTimer.setSingleShot(true);
    connect(&m_checkpointTimer, &QTimer::timeout, this, &AppController::queueSave);
    m_retryTimer.setSingleShot(true);
    m_retryTimer.setInterval(30000);
    connect(&m_retryTimer, &QTimer::timeout, this, [this] {
        if (autosaveDelay() > 0)
            queueSave();
    });
    m_savePoll.setInterval(50);
    connect(&m_savePoll, &QTimer::timeout, this, &AppController::pollSaves);

    m_refreshTimer.setSingleShot(true);
    m_refreshTimer.setInterval(250);
    connect(&m_refreshTimer, &QTimer::timeout, this, &AppController::refreshTree);

    connect(&m_watcher, &QFileSystemWatcher::directoryChanged, this, [this] {
        m_refreshTimer.start();
        refreshIndex();
    });
    qApp->installEventFilter(this);
    m_convertPoll.setInterval(200);
    connect(&m_convertPoll, &QTimer::timeout, this, &AppController::pollConversion);
    m_importPoll.setInterval(100);
    connect(&m_importPoll, &QTimer::timeout, this, &AppController::pollImport);
    m_recognizeTimer.setSingleShot(true);
    m_recognizeTimer.setInterval(2000);
    connect(&m_recognizeTimer, &QTimer::timeout, this, &AppController::recognizeOpenPage);
    m_recognitionPoll.setInterval(500);
    connect(&m_recognitionPoll, &QTimer::timeout, this, &AppController::pollRecognition);
    m_indexTimer.setInterval(400);
    connect(&m_indexTimer, &QTimer::timeout, this, &AppController::pollIndex);
    connect(&m_watcher, &QFileSystemWatcher::fileChanged, this, &AppController::onFileChanged);
    connect(qApp, &QCoreApplication::aboutToQuit, this, [this] {
        if (m_active.canvas)
            m_active.canvas->finishTextEditing();
        m_sound->leaveAll();
        saveNow();
        finishSaves();
    });
    connect(QGuiApplication::clipboard(), &QClipboard::dataChanged, this, [this] {
        if (!m_awaitingSnip)
            return;
        const QImage image = QGuiApplication::clipboard()->image();
        if (image.isNull())
            return;
        m_awaitingSnip = false;
        // Hand the snip over as a file, like the portal does; it is inserted by the time this returns.
        QTemporaryFile file(QDir::tempPath() + u"/ductus-snip-XXXXXX.png"_s);
        if (file.open() && image.save(&file, "PNG") && file.flush()) {
            file.close();
            Q_EMIT screenshotTaken(file.fileName());
        } else
            Q_EMIT screenshotFailed(tr("The screenshot could not be read."));
    });
    // Only open folders are watched; catch up on the rest when we come back.
    connect(qApp, &QGuiApplication::applicationStateChanged, this, [this](Qt::ApplicationState state) {
        // Android and iOS end apps in the background without notice: what's typed must be on disk by then.
        if (state != Qt::ApplicationActive) {
#if defined(Q_OS_ANDROID) || defined(Q_OS_IOS)
            if (m_active.canvas)
                m_active.canvas->finishTextEditing();
#endif
            // Elsewhere a box stays open for typing when the user comes back, and with automatic
            // saving off, looking at another window doesn't save either.
            if (autosaveDelay() > 0 || LeavesInBackground) {
                queueSave();
                finishSaves();
            }
        }
        if (state == Qt::ApplicationActive) {
            // Back from the system page that gives access to shared storage.
            if (m_awaitingShared && PlatformFiles::hasSharedAccess()) {
                m_awaitingShared = false;
                moveToSharedStorage();
            }
            m_refreshTimer.start();
            refreshIndex();
        }
    });
}

AppController::~AppController() = default;

bool AppController::eventFilter(QObject *watched, QEvent *event)
{
#if !defined(Q_OS_ANDROID) && !defined(Q_OS_IOS)
    // Some systems (KWin before Plasma 6.3) don't focus the window a pen touches, so keys and
    // the pointer stay with the window the mouse last clicked. Asked right after the press, the
    // compositor grants it. A moment later, so systems that focus it themselves come first.
    if (event->type() == QEvent::TabletPress) {
        auto *window = qobject_cast<QWindow *>(watched);
        if (window && !window->isActive() && window->type() == Qt::Window) {
            QTimer::singleShot(100, window, [window] {
                if (!window->isActive())
                    window->requestActivate();
            });
        }
    }
#endif
    switch (event->type()) {
    case QEvent::TabletPress:
    case QEvent::TabletMove:
    case QEvent::TouchBegin:
    case QEvent::TouchUpdate:
    case QEvent::MouseButtonPress:
    case QEvent::MouseMove:
    case QEvent::Wheel:
    case QEvent::KeyPress:
        // Every event would be thousands of calls a second while drawing.
        if (!m_lastInput.isValid() || m_lastInput.elapsed() > 100) {
            m_lastInput.start();
            m_recognizer->user_active();
            if (m_search)
                (*m_search)->user_active();
        }
        break;
    default:
        break;
    }
    return QObject::eventFilter(watched, event);
}

bool AppController::attempt(const std::function<void()> &action)
{
    try {
        action();
        return true;
    } catch (const rust::Error &e) {
        Q_EMIT errorOccurred(QString::fromUtf8(e.what()));
        return false;
    }
}

template <typename Call>
auto AppController::resultOf(Call call)
{
    std::invoke_result_t<Call> result{};
    attempt([&] { result = call(); });
    return result;
}

QString AppController::libraryPath() const
{
    return m_library ? toQ(library().root()) : QString();
}

QString AppController::libraryDisplayPath() const
{
    return PlatformFiles::displayPath(libraryPath());
}

QString AppController::nameProblem(const QString &name) const
{
    const QString n = name.trimmed();
    if (n.isEmpty())
        return {};
    if (n.startsWith(u'.'))
        return tr("A name can't start with a dot.");
    for (const QChar c : n) {
        if (u"/\\:*?\"<>|"_s.contains(c) || c.category() == QChar::Other_Control)
            return tr("A name can't contain “%1”: Windows and sync apps don't allow it in file names.").arg(c);
    }
    if (n.endsWith(u'.'))
        return tr("A name can't end with a dot.");
    return {};
}

void AppController::moveToBack()
{
    PlatformFiles::moveToBack();
}

QString AppController::currentPage() const
{
    return m_library ? toQ(library().open_page()) : QString();
}

QString AppController::currentTitle() const
{
    return displayName(currentPage());
}

bool AppController::isPdf(const QString &path)
{
    return path.endsWith(".pdf"_L1, Qt::CaseInsensitive);
}

QString AppController::parentOf(const QString &path) const
{
    const qsizetype slash = path.lastIndexOf(u'/');
    return slash < 0 ? QString() : path.left(slash);
}

bool AppController::inside(const QString &path, const QString &folder)
{
    return folder.isEmpty() || path == folder || path.startsWith(folder + u'/');
}

bool AppController::isFolder(const QString &path) const
{
    return QFileInfo(libraryPath() + u'/' + path).isDir();
}

void AppController::clearFocus(bool folders, bool notebooks)
{
    if (folders) {
        m_folderFocus.clear();
        QSettings().remove(u"tree/focus"_s);
    }
    if (notebooks) {
        m_notebookFocus.clear();
        QSettings().remove(u"tree/notebookFocus"_s);
    }
    if (folders || notebooks)
        Q_EMIT treeViewChanged();
}

void AppController::setCanvas(InkCanvas *canvas)
{
    if (canvas == m_active.canvas || !canvas)
        return;
    if (m_active.canvas)
        disconnect(m_active.canvas, nullptr, this, nullptr);
    m_active.canvas = canvas;
    if (!m_first)
        m_first = canvas;
    hookCanvas(canvas);
    openLibrary(defaultLibraryPath());
    Q_EMIT canvasChanged();
}

void AppController::setOtherCanvas(InkCanvas *canvas)
{
    if (canvas == m_other.canvas || !canvas || canvas == m_active.canvas)
        return;
    m_other.canvas = canvas;
    hookCanvas(canvas);
    Q_EMIT canvasChanged();
}

void AppController::hookCanvas(InkCanvas *canvas)
{
    // Touching the other half makes it the active one before anything is drawn there.
    connect(canvas, &InkCanvas::pressed, this, [this, canvas] { activate(canvas); });
    connect(canvas, &InkCanvas::edited, this, [this, canvas] {
        activate(canvas);
        if (canvas == m_active.canvas)
            onCanvasEdited();
    });
    m_sound->hookCanvas(canvas);
    // Not from within the canvas's own undo, as this loads another document into it.
    connect(canvas, &InkCanvas::pageStepRequested, this,
            [this, canvas](bool redo) { stepPages(canvas, redo); }, Qt::QueuedConnection);
}

QString AppController::otherPage() const
{
    return m_library ? toQ(library().parked_page()) : QString();
}

void AppController::activate(InkCanvas *canvas)
{
    if (!canvas || canvas == m_active.canvas || canvas != m_other.canvas)
        return;
    saveNow();
    finishSaves();
    // Unsaved changes stay with their half and are tried again there.
    std::swap(m_active, m_other);
    if (m_library)
        library().swap_open();
    if (m_active.dirty != m_other.dirty)
        Q_EMIT unsavedChanged();
    m_recognitionUnsaved = false;
    storePanes();
    refreshTree();
    Q_EMIT canvasChanged();
    Q_EMIT openPagesChanged();
    Q_EMIT currentPageChanged();
}

void AppController::moveTab(const QString &path, InkCanvas *to)
{
    if (!m_library || !to || (to != m_active.canvas && to != m_other.canvas))
        return;
    const Pane *from = m_active.tabs.contains(path)  ? &m_active
                       : m_other.tabs.contains(path) ? &m_other
                                                     : nullptr;
    if (from) {
        const Pane &target = to == m_active.canvas ? m_active : m_other;
        // A half's only tab moving into an empty half would show the same thing.
        if (from == &target || (from->tabs.size() == 1 && target.tabs.isEmpty()))
            return;
        activate(from->canvas);
        if (!flushPage())
            return;
        closeTab(path);
    }
    activate(to);
    openInNewTab(path);
}

void AppController::openBeside(const QString &path)
{
    moveTab(path, m_other.canvas);
}

void AppController::openLibrary(const QString &pathOrUrl)
{
    m_heldRecent.clear();
    if (!prepareClose())
        return;
    const QString path = PlatformFiles::folderPath(pathOrUrl);
    if (path.isEmpty()) {
        Q_EMIT errorOccurred(tr("Ductus can only keep notes in a folder on this device's storage."));
        return;
    }
    if (!PlatformFiles::insideApp(path) && !PlatformFiles::hasSharedAccess()) {
        Q_EMIT errorOccurred(tr("Allow Ductus to use your files first, then choose the folder again."));
        PlatformFiles::requestSharedAccess();
        return;
    }
    m_sound->leaveAll();
    const bool ok = attempt([&] { m_library.emplace(open_library(toStd(path), toStd(dataDir()))); });
    if (!ok)
        return;
    if (PlatformFiles::canChooseLibrary() && !qEnvironmentVariableIsSet("DUCTUS_LIBRARY"))
        QSettings().setValue(u"library/path"_s, path);
    const QString starter = ensureStarterContent();
    m_sound->recover();
    refreshTree();
    // The search index lives in the cache: it can always be rebuilt.
    m_search.reset();
    QString cache = qEnvironmentVariable("DUCTUS_CACHE_DIR");
    if (cache.isEmpty())
        cache = QStandardPaths::writableLocation(QStandardPaths::CacheLocation);
    attempt([&] { m_search.emplace(open_search(toStd(cache), toStd(path), toStd(dataDir()))); });
    refreshIndex();
    readScans();
    Q_EMIT libraryChanged();

    // Both halves start empty, the first canvas on the left as the active one.
    if (m_other.canvas && m_active.canvas != m_first) {
        std::swap(m_active.canvas, m_other.canvas);
        Q_EMIT canvasChanged();
    }
    empty(m_other);

    // A closed page stays closed; a new library starts on its starter page.
    const auto exists = [this](const QString &page) {
        return QFileInfo::exists(pageFile(page));
    };
    const auto stored = [&](const QVariantMap &pane, QString *page) {
        QStringList tabs;
        for (const QString &tab : pane.value(u"tabs"_s).toStringList())
            if (exists(tab))
                tabs << tab;
        *page = pane.value(u"page"_s).toString();
        if (!tabs.contains(*page))
            *page = tabs.value(0);
        return tabs;
    };
    const QVariantMap record =
        QSettings().value(u"library/panes"_s).toMap().value(settingsKey(libraryPath())).toMap();
    QString last;
    QStringList tabs = stored(record.value(u"first"_s).toMap(), &last);
    if (!starter.isEmpty()) {
        last = starter;
        tabs = {starter};
    }
    m_active.views.clear();
    m_active.preview.clear();
    setOpenPages(tabs);
    if (!last.isEmpty()) {
        openInNewTab(last);
    } else {
        empty(m_active);
        setDirty(false);
        Q_EMIT openPagesChanged();
        Q_EMIT currentPageChanged();
    }
    // The other half of a split comes back too.
    QString beside;
    const QStringList besideTabs = stored(record.value(u"second"_s).toMap(), &beside);
    if (!last.isEmpty() && starter.isEmpty() && m_other.canvas && !beside.isEmpty()
        && !tabs.contains(beside)) {
        activate(m_other.canvas);
        QStringList own;
        for (const QString &tab : besideTabs)
            if (!m_other.tabs.contains(tab))
                own << tab;
        setOpenPages(own);
        openInNewTab(beside);
        if (record.value(u"active"_s).toInt() == 0)
            activate(m_other.canvas);
    }
}

bool AppController::softwareRendering() const
{
    return ::softwareRendering();
}

void AppController::setSoftwareRendering(bool on)
{
    if (on == softwareRendering())
        return;
    QSettings().setValue(u"display/software"_s, on);
    Q_EMIT softwareRenderingChanged();
}

bool AppController::canChooseLibrary() const
{
    return PlatformFiles::canChooseLibrary();
}

bool AppController::notesInsideApp() const
{
    return PlatformFiles::insideApp(libraryPath());
}

bool AppController::storageQuestionPending() const
{
    return notesInsideApp() && !qEnvironmentVariableIsSet("DUCTUS_LIBRARY")
           && !QSettings().value(u"library/storageAsked"_s, false).toBool();
}

void AppController::storageQuestionAnswered()
{
    QSettings().setValue(u"library/storageAsked"_s, true);
}

void AppController::useSharedStorage()
{
    if (PlatformFiles::hasSharedAccess()) {
        moveToSharedStorage();
        return;
    }
    m_awaitingShared = true;
    PlatformFiles::requestSharedAccess();
}

void AppController::moveToSharedStorage()
{
    const QString from = libraryPath();
    const QString to = PlatformFiles::sharedLibraryPath();
    if (!m_library || from == to || !notesInsideApp())
        return;
    if (m_active.canvas)
        m_active.canvas->finishTextEditing();
    if (!prepareClose())
        return;
    const QString page = currentPage();
    m_sound->leaveAll();
    m_search.reset();
    m_library.reset();
    if (!attempt([&] { relocate_library(toStd(from), toStd(to), toStd(dataDir())); })) {
        openLibrary(from);
        return;
    }
    openLibrary(to);
    if (!page.isEmpty())
        openPage(page);
    Q_EMIT notice(tr("Your notes are now in Documents/Ductus, where backups and sync apps find them."));
}

QString AppController::ensureStarterContent()
{
    return resultOf([&] {
        if (!library().is_empty() || !m_active.canvas)
            return QString();
        const rust::String notebook = library().create_folder("", toStd(tr("My Notebook")));
        library().set_color(notebook, "#5a43c0");
        library().set_notebook(notebook, notebook);
        expand(toQ(notebook));
        return toQ(library().create_page(notebook, toStd(tr("First page")), m_active.canvas->engine()));
    });
}

void AppController::storePanes()
{
    if (!m_library)
        return;
    const QVariantMap active{{u"tabs"_s, m_active.tabs}, {u"page"_s, currentPage()}};
    const QVariantMap other{{u"tabs"_s, m_other.tabs}, {u"page"_s, otherPage()}};
    const bool firstActive = m_active.canvas == m_first;
    QSettings settings;
    QVariantMap panes = settings.value(u"library/panes"_s).toMap();
    if (m_active.tabs.isEmpty() && m_other.tabs.isEmpty())
        panes.remove(settingsKey(libraryPath()));
    else
        panes.insert(settingsKey(libraryPath()), QVariantMap{{u"first"_s, firstActive ? active : other},
                                                             {u"second"_s, firstActive ? other : active},
                                                             {u"active"_s, firstActive ? 0 : 1}});
    settings.setValue(u"library/panes"_s, panes);
}

void AppController::closePage()
{
    const QString page = currentPage();
    if (!m_library || !m_active.canvas || page.isEmpty())
        return;
    const qsizetype at = m_active.tabs.indexOf(page);
    QStringList rest = m_active.tabs;
    rest.removeAll(page);
    if (!rest.isEmpty()) {
        showPage(rest.at(qBound(qsizetype(0), at, rest.size() - 1)), false);
        if (currentPage() != page)
            closeTab(page);
        return;
    }
    m_active.canvas->finishTextEditing();
    if (!flushPage())
        return;
    library().close_page();
    unloadPage();
}

void AppController::setHoldRecent(bool hold)
{
    if (hold == m_holdRecent)
        return;
    m_holdRecent = hold;
    Q_EMIT holdRecentChanged();
    if (hold || m_heldRecent.isEmpty() || !m_library)
        return;
    for (const QString &page : std::as_const(m_heldRecent))
        attempt([&] { library().add_recent(toStd(page)); });
    m_heldRecent.clear();
    refreshTree();
}

void AppController::openInNewTab(const QString &path)
{
    showPage(path, true);
}

void AppController::keepTab(const QString &path)
{
    if (path.isEmpty())
        return;
    if (path == m_active.preview)
        m_active.preview.clear();
    else if (path == m_other.preview)
        m_other.preview.clear();
    else
        return;
    Q_EMIT openPagesChanged();
}

void AppController::closeTab(const QString &path)
{
    if (m_other.tabs.contains(path)) {
        if (path == otherPage()) {
            activate(m_other.canvas);
            closePage();
            return;
        }
        m_other.tabs.removeAll(path);
        m_other.views.remove(path);
        if (m_other.preview == path)
            m_other.preview.clear();
        storePanes();
        Q_EMIT openPagesChanged();
        return;
    }
    if (path == currentPage()) {
        closePage();
        return;
    }
    m_active.views.remove(path);
    QStringList tabs = m_active.tabs;
    tabs.removeAll(path);
    setOpenPages(tabs);
}

void AppController::switchTab(int delta)
{
    const qsizetype count = m_active.tabs.size();
    if (count < 2)
        return;
    const qsizetype at = m_active.tabs.indexOf(currentPage());
    showPage(m_active.tabs.at(((at + delta) % count + count) % count), false);
}

void AppController::setOpenPages(const QStringList &pages)
{
    const bool changed = pages != m_active.tabs;
    m_active.tabs = pages;
    if (!pages.contains(m_active.preview))
        m_active.preview.clear();
    storePanes();
    if (changed)
        Q_EMIT openPagesChanged();
}

QString AppController::moved(const QString &path, const QString &from, const QString &to)
{
    if (path == from)
        return to;
    if (path.startsWith(from + u'/'))
        return to + path.mid(from.size());
    return path;
}

void AppController::followMove(const QString &from, const QString &to)
{
    QSet<QString> expanded;
    for (const QString &folder : std::as_const(m_expanded))
        expanded.insert(moved(folder, from, to));
    m_expanded = expanded;
    storeExpanded();
    for (Pane *pane : {&m_active, &m_other}) {
        for (QString &page : pane->tabs)
            page = moved(page, from, to);
        pane->preview = moved(pane->preview, from, to);
        QHash<QString, View> views;
        for (auto it = pane->views.cbegin(); it != pane->views.cend(); ++it)
            views.insert(moved(it.key(), from, to), it.value());
        pane->views = views;
    }
    m_sound->follow([&](const QString &page) { return moved(page, from, to); });
    storePanes();
    Q_EMIT openPagesChanged();
}

void AppController::insertBlankPage()
{
    if (!m_active.canvas)
        return;
    QVariantList pages;
    const int current = qMax(0, m_active.canvas->currentSheet());
    for (int i = 0; i < m_active.canvas->sheetCount(); ++i) {
        pages.append(QVariantMap{{u"from"_s, i}});
        if (i == current)
            pages.append(QVariantMap{{u"from"_s, i}, {u"blank"_s, true}});
    }
    if (arrangePages(m_active.canvas, pages))
        Q_EMIT notice(tr("Blank page added."));
}

bool AppController::arrangePages(InkCanvas *canvas, const QVariantList &pages)
{
    // The panel may be the other half's.
    activate(canvas);
    if (canvas != m_active.canvas)
        return false;
    rust::Vec<SheetMove> sheets;
    for (const QVariant &page : pages) {
        const QVariantMap p = page.toMap();
        sheets.push_back({static_cast<std::uint32_t>(p.value(u"from"_s).toInt()),
                          static_cast<std::uint8_t>(p.value(u"turns"_s).toInt() & 3),
                          p.value(u"blank"_s).toBool()});
    }
    return changePages([&] { library().arrange_sheets(m_active.canvas->engine(), std::move(sheets)); });
}

bool AppController::insertPdfPages(InkCanvas *canvas, const QString &fileOrUrl, int after)
{
    activate(canvas);
    if (canvas != m_active.canvas || after < 0)
        return false;
    const QString file = readableOrError(fileOrUrl);
    if (file.isEmpty())
        return false;
    int count = 0;
    if (!changePages([&] {
            count = int(library().insert_pdf(m_active.canvas->engine(), toStd(file), std::uint32_t(after)));
        }))
        return false;
    m_active.canvas->focusSheet(after + 1);
    Q_EMIT notice(tr("%n page(s) added.", nullptr, count));
    return true;
}

void AppController::stepPages(InkCanvas *canvas, bool redo)
{
    activate(canvas);
    if (canvas == m_active.canvas)
        changePages([&] { library().undo_sheets(redo); }, true);
}

/// Around a change to the open page's file: saved before, loaded again after.
bool AppController::changePages(const std::function<void()> &change, bool stepped)
{
    const QString page = currentPage();
    if (!m_library || !m_active.canvas || page.isEmpty())
        return false;
    m_active.canvas->finishTextEditing();
    if (!flushPage())
        return false;
    // The pages asked for are those shown, not the ones another device has just written.
    if (library().changed_on_disk(toStd(page))) {
        onFileChanged(pageFile(page));
        return false;
    }
    if (!attempt(change))
        return false;
    openPage(page);
    // Text boxes of a PDF are laid out by the canvas, for other readers. An earlier state may have
    // links that followed a page since.
    if (stepped || (isPdf(page) && !textInPlace(m_active.canvas->engine()).isEmpty())) {
        setDirty(true);
        queueSave();
    }
    refreshIndex();
    updatePageSteps();
    return true;
}

void AppController::updatePageSteps()
{
    if (m_active.canvas && m_library)
        m_active.canvas->setPageSteps(library().can_undo_sheets(), library().can_redo_sheets());
}

void AppController::refreshTree()
{
    if (!m_library)
        return;
    // The focus is gone, no notebook any more, or belongs to another library.
    const auto gone = [this](const QString &folder) {
        return !folder.isEmpty() && !isFolder(folder);
    };
    clearFocus(gone(m_folderFocus),
               gone(m_notebookFocus) || (!m_notebookFocus.isEmpty() && notebookName(m_notebookFocus).isEmpty()));
    QStringList expanded(m_expanded.begin(), m_expanded.end());
    attempt([&] {
        const rust::Vec<TreeRow> rows =
            library().rows(toStd(expanded.join(u'\n')),
                               static_cast<std::uint8_t>(treeFilter()), m_notebookView,
                               toStd(treeFocus()), toStd(m_keepVisible));
        QList<NotebookModel::Row> out;
        out.reserve(static_cast<qsizetype>(rows.size()));
        for (const TreeRow &r : rows) {
            out.append({toQ(r.name), toQ(r.path), int(r.depth), r.is_folder, r.is_pdf,
                        toQ(r.color), r.has_children, r.expanded, r.conflict, r.is_file,
                        toQ(r.subtitle), r.pinned, r.quick, r.is_notebook, toQ(r.section),
                        toQ(r.notebook_name), toQ(r.kind), toQ(r.placeholder)});
        }
        m_tree.setRows(std::move(out));
    });
    m_tree.setCurrent(currentPage());
    QTimer::singleShot(0, this, &AppController::renewWatch);
}

void AppController::rewatch()
{
    if (!m_library)
        return;
    // Only the root and open folders: collapsed ones are checked when the app is activated.
    const QString root = libraryPath();
    QSet<QString> wanted{root};
    for (const QString &folder : std::as_const(m_expanded)) {
        const QString dir = root + u'/' + folder;
        if (QFileInfo(dir).isDir())
            wanted.insert(dir);
    }
    for (const QString &page : {currentPage(), otherPage()})
        if (!page.isEmpty())
            wanted.insert(pageFile(page));
    // The page file is always re-added: an atomic save replaces it.
    const QStringList files = m_watcher.files();
    if (!files.isEmpty())
        m_watcher.removePaths(files);
    QStringList stale;
    for (const QString &dir : m_watcher.directories())
        if (!wanted.remove(dir))
            stale << dir;
    if (!stale.isEmpty())
        m_watcher.removePaths(stale);
    if (!wanted.isEmpty())
        m_watcher.addPaths(QStringList(wanted.begin(), wanted.end()));
}

void AppController::renewWatch()
{
    rewatch();
    // A save still being written renews the watch once it is done.
    if (!m_library || library().saving())
        return;
    // A change made while the files were not watched is never reported.
    for (const QString &page : {currentPage(), otherPage()})
        if (!page.isEmpty() && library().changed_on_disk(toStd(page)))
            onFileChanged(pageFile(page));
}

void AppController::openPage(const QString &path)
{
    showPage(path, false);
}

void AppController::showPage(const QString &path, bool newTab)
{
    if (!m_library || !m_active.canvas)
        return;
    // A page shows in one half only: its own.
    if (m_other.tabs.contains(path))
        activate(m_other.canvas);
    m_active.canvas->finishTextEditing();
    if (!flushPage())
        return;
    const QString before = currentPage();
    CanvasEngine &engine = m_active.canvas->engine();
    if (m_active.tabs.contains(before))
        m_active.views.insert(before, viewOf(engine));
    const bool ok = attempt([&] { library().load_into(toStd(path), engine); });
    if (!ok)
        return;
    // A tab comes back scrolled where it was left.
    if (const auto view = m_active.views.constFind(path); view != m_active.views.cend())
        engine.set_view(view->zoom, view->x, view->y);
    m_active.canvas->documentReplaced();
    m_active.savedRevision = m_active.canvas->revision();
    setDirty(false);
    storePanes();
    if (!m_active.tabs.contains(path)) {
        QStringList tabs = m_active.tabs;
        const qsizetype preview = tabs.indexOf(m_active.preview);
        if (!newTab && preview >= 0) {
            m_active.views.remove(m_active.preview);
            tabs[preview] = path;
        } else {
            const qsizetype at = tabs.indexOf(before);
            tabs.insert(at < 0 ? tabs.size() : at + 1, path);
        }
        if (!newTab)
            m_active.preview = path;
        setOpenPages(tabs);
    } else if (newTab) {
        keepTab(path);
    }
    if (m_holdRecent)
        m_heldRecent << path;
    else
        attempt([&] { library().add_recent(toStd(path)); });
    expandTo(path);
    // The open page is always in the sidebar.
    clearFocus(!inside(path, m_folderFocus), !inside(path, m_notebookFocus));
    refreshTree();
    Q_EMIT currentPageChanged();
}

void AppController::expand(const QString &folder)
{
    if (m_expanded.contains(folder))
        return;
    m_expanded.insert(folder);
    storeExpanded();
}

void AppController::expandTo(const QString &path)
{
    for (QString folder = parentOf(path); !folder.isEmpty(); folder = parentOf(folder))
        expand(folder);
}

void AppController::storeExpanded()
{
    QStringList list(m_expanded.begin(), m_expanded.end());
    list.sort();
    QSettings().setValue(u"tree/expanded"_s, list);
}

void AppController::toggleExpanded(const QString &path)
{
    if (!m_expanded.remove(path))
        expand(path);
    refreshTree();
}

QString AppController::newFolder(const QString &parent, bool section)
{
    if (!m_library)
        return {};
    const QString path = resultOf([&] {
        const QString base = section ? tr("New section") : tr("New folder");
        return toQ(library().create_folder(toStd(parent), library().unique_name(toStd(parent), toStd(base))));
    });
    if (path.isEmpty())
        return {};
    // Like a new notebook, so it is never an empty, hidden folder.
    if (section && !createPage(path).isEmpty()) {
        expand(path);
    }
    // Shown even while empty folders are hidden, to be named right away.
    m_keepVisible = path;
    expandTo(path);
    refreshTree();
    Q_EMIT renameRequested(path);
    Q_EMIT revealRequested(path);
    return path;
}

QString AppController::addNotebook(const QString &location, const QString &name, bool ownFolder)
{
    if (!m_library || name.trimmed().isEmpty())
        return {};
    QString folder = location;
    QString page;
    const bool ok = attempt([&] {
        if (ownFolder) {
            const rust::String unique = library().unique_name(toStd(location), toStd(name.trimmed()));
            folder = toQ(library().create_folder(toStd(location), unique));
        }
        library().set_notebook(toStd(folder), toStd(name));
    });
    if (!ok || folder.isEmpty())
        return {};
    if (ownFolder)
        page = createPage(folder);
    expand(folder);
    if (!page.isEmpty())
        openInNewTab(page);
    else
        refreshTree();
    Q_EMIT revealRequested(folder);
    return folder;
}

QVariantMap AppController::newPagePaper() const
{
    QString kind = u"endless"_s;
    QString pattern = u"dotted"_s;
    bool landscape = false;
    const QSettings settings;
    if (settings.value(u"pages/useDefault"_s, false).toBool()) {
        kind = settings.value(u"pages/kind"_s, kind).toString();
        landscape = settings.value(u"pages/landscape"_s, false).toBool();
        pattern = settings.value(u"pages/pattern"_s, pattern).toString();
    } else if (m_active.canvas && m_active.canvas->pageKind() != "pdf"_L1) {
        kind = m_active.canvas->pageKind();
        landscape = m_active.canvas->pageLandscape();
        pattern = m_active.canvas->pagePattern();
    }
    return {{u"kind"_s, kind}, {u"landscape"_s, landscape}, {u"pattern"_s, pattern}};
}

QString AppController::addPage(const QString &folder, const QString &name, const QVariantMap &paper)
{
    if (!m_library || !m_active.canvas || !ensureFolder(folder))
        return {};
    const QString path = createPage(folder, name, paper);
    if (!path.isEmpty()) {
        openInNewTab(path);
        Q_EMIT revealRequested(path);
    }
    return path;
}

bool AppController::ensureFolder(const QString &folder)
{
    if (folder != inboxFolder() || isFolder(folder))
        return true;
    return attempt([&] {
        library().create_folder("", toStd(folder));
        library().set_notebook(toStd(folder), toStd(folder));
    });
}

QString AppController::inboxFolder() const
{
    return tr("Inbox");
}

QString AppController::defaultPageFolder() const
{
    const QString page = currentPage();
    if (!page.isEmpty() && !notebookOf(page).isEmpty())
        return parentOf(page);
    return inboxFolder();
}

QString AppController::defaultNotebookLocation() const
{
    // The folder looked at under Folders, else beside the open page's notebook.
    if (!m_notebookView && !m_folderFocus.isEmpty())
        return m_folderFocus;
    return parentOf(notebookOf(currentPage()));
}

QString AppController::placeLabel(const QString &folder) const
{
    QStringList parts{displayName(QString())};
    const QStringList names = folder.split(u'/', Qt::SkipEmptyParts);
    for (qsizetype i = 0; i < names.size(); ++i) {
        const QString notebook = notebookName(names.mid(0, i + 1).join(u'/'));
        parts << (notebook.isEmpty() ? names[i] : notebook);
    }
    return parts.join(u" \u203a "_s);
}

QVariantList AppController::notebookList() const
{
    return m_library ? placeRows(library().notebook_list()) : QVariantList();
}

QString AppController::uniqueName(const QString &folder, const QString &name) const
{
    return m_library ? toQ(library().unique_name(toStd(folder), toStd(name.trimmed()))) : name;
}

QVariantList AppController::pageTargets() const
{
    if (!m_library)
        return {};
    QVariantList out = placeRows(library().page_targets());
    const QString inbox = inboxFolder();
    const auto isInbox = [&](const QVariant &target) { return target.toMap().value(u"path"_s) == inbox; };
    if (std::none_of(out.cbegin(), out.cend(), isInbox))
        out.prepend(QVariantMap{{u"path"_s, inbox}, {u"name"_s, inbox}});
    return out;
}

QVariantList AppController::subfolders(const QString &folder) const
{
    return m_library ? placeRows(library().subfolders(toStd(folder))) : QVariantList();
}

void AppController::setNotebook(const QString &folder, const QString &name)
{
    if (m_library && attempt([&] { library().set_notebook(toStd(folder), toStd(name)); }))
        refreshTree();
}

QString AppController::notebookName(const QString &folder) const
{
    return m_library ? toQ(library().notebook_name(toStd(folder))) : QString();
}

QString AppController::notebookOf(const QString &path) const
{
    return m_library ? toQ(library().notebook_of(toStd(path))) : QString();
}

QString AppController::dataDir()
{
    const QString dir = qEnvironmentVariable("DUCTUS_DATA_DIR");
    if (!dir.isEmpty())
        return dir;
    // Local app data on Windows: history and models are large and per device.
    return QStandardPaths::writableLocation(QStandardPaths::AppLocalDataLocation);
}

void AppController::showLibraryData()
{
    if (m_library)
        QDesktopServices::openUrl(QUrl::fromLocalFile(toQ(library().data_dir())));
}

QString AppController::displayName(const QString &path) const
{
    const QString name = (path.isEmpty() ? libraryPath() : path).section(u'/', -1);
    // PDFs show without their extension, as in the sidebar.
    if (!path.isEmpty() && isPdf(name))
        return name.chopped(4);
    return name;
}

void AppController::showInNotebooks(const QString &path)
{
    setNotebookView(true);
    if (!inside(path, m_notebookFocus))
        setTreeFocus(QString());
    expand(path);
    refreshTree();
    Q_EMIT revealRequested(path);
}

QString AppController::createPage(const QString &parent, const QString &baseName, const QVariantMap &paper)
{
    if (!m_library || !m_active.canvas)
        return {};
    return resultOf([&] {
        const QString base = baseName.trimmed().isEmpty() ? tr("Untitled page") : baseName.trimmed();
        const QVariantMap style = paper.isEmpty() ? newPagePaper() : paper;
        return toQ(library().create_page_styled(
            toStd(parent), library().unique_name(toStd(parent), toStd(base)), m_active.canvas->engine(),
            toStd(style.value(u"kind"_s).toString()), style.value(u"landscape"_s).toBool(),
            toStd(style.value(u"pattern"_s).toString())));
    });
}

QString AppController::relocate(const QString &path, const std::function<rust::String()> &move)
{
    if (!m_library || !prepareClose())
        return {};
    m_sound->release([&](const QString &page) { return inside(page, path); });
    const rust::Vec<rust::String> linked = linkedPages(path);
    const QString to = resultOf([&] { return toQ(move()); });
    if (to.isEmpty())
        return {};
    followMove(path, to);
    relinkPages(linked, path, to);
    refreshTree();
    refreshIndex();
    Q_EMIT currentPageChanged();
    return to;
}

QString AppController::rename(const QString &path, const QString &name)
{
    return relocate(path, [&] {
        const rust::String renamed = library().rename(toStd(path), toStd(name));
        if (m_keepVisible == path)
            m_keepVisible = toQ(renamed);
        return renamed;
    });
}

QString AppController::moveTo(const QString &path, const QString &parent)
{
    if (parentOf(path) == parent)
        return {};
    const QString to = relocate(path, [&] {
        const rust::String place = library().move_to(toStd(path), toStd(parent), -1);
        m_keepVisible = toQ(place);
        expandTo(m_keepVisible);
        return place;
    });
    if (to.isEmpty())
        return {};
    const QString notebook = notebookName(notebookOf(to));
    Q_EMIT notice(tr("Moved to %1.").arg(notebook.isEmpty() ? displayName(parent) : notebook));
    return to;
}

QString AppController::neighbourOf(const QString &path) const
{
    // The next tab that stays, else the last one.
    const QStringList &tabs = m_active.tabs;
    const qsizetype at = tabs.indexOf(currentPage());
    for (qsizetype i = at + 1; i < tabs.size(); ++i)
        if (!inside(tabs[i], path))
            return tabs[i];
    for (qsizetype i = tabs.size() - 1; i >= 0; --i)
        if (!inside(tabs[i], path))
            return tabs[i];
    // Without tabs, the page after it in the sidebar, else the one before.
    const QString parent = parentOf(path);
    QStringList pages;
    for (const NotebookModel::Row &row : m_tree.rows()) {
        if (!row.quick && row.placeholder.isEmpty() && !row.isFolder && !row.isFile
            && (row.path == path || parentOf(row.path) == parent) && !pages.contains(row.path))
            pages << row.path;
    }
    const qsizetype own = pages.indexOf(path);
    return own < 0 ? QString() : pages.value(own + 1, pages.value(own - 1));
}

QString AppController::shownName(const QString &path) const
{
    for (const NotebookModel::Row &row : m_tree.rows())
        if (row.path == path)
            return row.isNotebook && !row.notebookName.isEmpty() ? row.notebookName : row.name;
    return path.section(u'/', -1);
}

void AppController::remove(const QString &path)
{
    if (!m_library)
        return;
    const auto goes = [&](const QString &page) { return !page.isEmpty() && inside(page, path); };
    const bool openGoes = goes(currentPage());
    const bool besideGoes = goes(otherPage());
    if ((openGoes || besideGoes) && !prepareClose())
        return;
    m_sound->leave(goes);
    const QString neighbour = openGoes ? neighbourOf(path) : QString();
    const QString name = shownName(path);
    const QString id = resultOf([&] { return toQ(library().remove(toStd(path))); });
    if (id.isEmpty())
        return;
    for (Pane *pane : {&m_active, &m_other}) {
        pane->tabs.removeIf(goes);
        pane->views.removeIf([&](const auto &view) { return goes(view.key()); });
        if (goes(pane->preview))
            pane->preview.clear();
    }
    // The other half of a split shows another of its tabs.
    if (besideGoes && m_other.canvas) {
        if (m_other.tabs.isEmpty()) {
            empty(m_other);
        } else {
            InkCanvas *back = m_active.canvas;
            activate(m_other.canvas);
            openPage(m_active.tabs.first());
            activate(back);
        }
    }
    storePanes();
    Q_EMIT openPagesChanged();
    refreshTree();
    refreshIndex();
    if (!neighbour.isEmpty())
        openPage(neighbour);
    else if (openGoes)
        unloadPage();
    Q_EMIT trashed(name, id);
}

QString AppController::readableOrError(const QString &fileOrUrl)
{
    const QString file = PlatformFiles::readable(fileOrUrl);
    if (file.isEmpty())
        Q_EMIT errorOccurred(tr("%1 can't be read.").arg(PlatformFiles::displayName(fileOrUrl)));
    return file;
}

void AppController::empty(Pane &pane)
{
    pane.tabs.clear();
    pane.preview.clear();
    pane.views.clear();
    if (!pane.canvas)
        return;
    pane.canvas->engine().unload();
    pane.canvas->documentReplaced();
    pane.savedRevision = pane.canvas->revision();
}

void AppController::unloadPage()
{
    empty(m_active);
    setDirty(false);
    storePanes();
    refreshTree();
    Q_EMIT openPagesChanged();
    Q_EMIT currentPageChanged();
    // The emptied half of a split gives way to the other.
    if (!m_other.tabs.isEmpty())
        activate(m_other.canvas);
}

QVariantList AppController::trashRows()
{
    QVariantList out;
    if (!m_library)
        return out;
    for (const TrashRow &row : resultOf([&] { return library().trash_rows(); })) {
        out << QVariantMap{
            {u"id"_s, toQ(row.id)},
            {u"name"_s, toQ(row.name)},
            {u"location"_s, toQ(row.location)},
            {u"kind"_s, toQ(row.kind)},
            {u"deleted"_s, QDateTime::fromMSecsSinceEpoch(qint64(row.deleted))},
        };
    }
    return out;
}

QString AppController::restoreFromTrash(const QString &id)
{
    if (!m_library)
        return {};
    const QString rel = resultOf([&] { return toQ(library().restore(toStd(id))); });
    if (rel.isEmpty())
        return {};
    Q_EMIT trashGone(id);
    m_keepVisible = rel;
    refreshTree();
    refreshIndex();
    // A page opens; a folder is revealed.
    if (isFolder(rel))
        reveal(rel);
    else
        openInNewTab(rel);
    Q_EMIT notice(tr("“%1” is back.").arg(rel.section(u'/', -1)));
    return rel;
}

void AppController::purgeFromTrash(const QString &id)
{
    if (m_library && attempt([&] { library().purge(toStd(id)); }))
        Q_EMIT trashGone(id);
}

void AppController::emptyTrash()
{
    if (m_library && attempt([&] { library().empty_trash(); }))
        Q_EMIT trashGone({});
}

QVariantList AppController::pageVersions(const QString &path)
{
    QVariantList out;
    if (!m_library || path.isEmpty())
        return out;
    for (const std::uint64_t ms : resultOf([&] { return library().versions(toStd(path)); })) {
        out << QVariantMap{
            {u"saved"_s, double(ms)},
            {u"date"_s, QDateTime::fromMSecsSinceEpoch(qint64(ms))},
        };
    }
    return out;
}

bool AppController::restoreVersion(const QString &path, double saved)
{
    if (!m_library)
        return false;
    const bool isOpen = path == currentPage();
    if ((isOpen || path == otherPage()) && !prepareClose())
        return false;
    if (!attempt([&] { library().restore_version(toStd(path), std::uint64_t(saved)); }))
        return false;
    if (isOpen)
        openPage(path);
    refreshIndex();
    Q_EMIT notice(tr("The earlier version is back. The one it replaced is kept as a version too."));
    return true;
}

QString AppController::conflictOriginal(const QString &path) const
{
    return m_library ? toQ(library().conflict_original(toStd(path))) : QString();
}

void AppController::compareConflict(const QString &copy)
{
    const QString original = conflictOriginal(copy);
    if (original.isEmpty())
        return;
    openPage(original);
    openBeside(copy);
}

bool AppController::keepConflictCopy(const QString &copy)
{
    const QString original = conflictOriginal(copy);
    if (original.isEmpty() || !prepareClose())
        return false;
    finishSaves();
    if (!attempt([&] { library().keep_conflict_copy(toStd(original), toStd(copy)); }))
        return false;
    // Only now that its contents are in place.
    remove(copy);
    if (original == currentPage())
        openPage(original);
    Q_EMIT notice(tr("This version is the page now. The other one is among its earlier versions."));
    return true;
}

bool AppController::combineConflict(const QString &copy)
{
    const QString original = conflictOriginal(copy);
    if (original.isEmpty() || !prepareClose())
        return false;
    openPage(original);
    if (currentPage() != original)
        return false;
    std::size_t added = 0;
    if (!attempt([&] { added = library().combine_with(toStd(copy), m_active.canvas->engine()); }))
        return false;
    if (added > 0) {
        m_active.canvas->itemsAdded();
        // The copy goes only once the page holds its contents.
        if (!flushPage())
            return false;
        finishSaves();
        if (m_active.dirty)
            return false;
    }
    remove(copy);
    Q_EMIT notice(added > 0 ? tr("Both versions are on the page now. The copy is in the trash.")
                            : tr("The page already had everything. The copy is in the trash."));
    return true;
}

QString AppController::copyVersion(const QString &path, double saved)
{
    if (!m_library)
        return {};
    const QDateTime when = QDateTime::fromMSecsSinceEpoch(qint64(saved));
    const QString name = tr("%1 (%2)").arg(displayName(path), when.toString(u"yyyy-MM-dd HH.mm"_s));
    const QString rel = resultOf([&] {
        return toQ(library().copy_version(toStd(path), std::uint64_t(saved), toStd(name)));
    });
    if (rel.isEmpty())
        return {};
    m_keepVisible = rel;
    refreshTree();
    refreshIndex();
    openInNewTab(rel);
    return rel;
}

void AppController::setColor(const QString &path, const QString &color)
{
    if (m_library && attempt([&] { library().set_color(toStd(path), toStd(color)); }))
        refreshTree();
}

bool AppController::inNotebookList(const QString &path) const
{
    return m_notebookView && std::any_of(m_tree.rows().cbegin(), m_tree.rows().cend(), [&](const auto &row) {
        return !row.quick && row.path == path && row.isNotebook && row.depth == 0;
    });
}

QStringList AppController::moveSiblings(const QString &path) const
{
    const bool notebooks = inNotebookList(path);
    const QString parent = parentOf(path);
    QStringList siblings;
    for (const NotebookModel::Row &row : m_tree.rows()) {
        const bool sibling = notebooks ? row.isNotebook && row.depth == 0
                                       : row.placeholder.isEmpty() && parentOf(row.path) == parent;
        if (sibling && !row.quick && !siblings.contains(row.path))
            siblings << row.path;
    }
    return siblings;
}

int AppController::moveOptions(const QString &path) const
{
    const QStringList siblings = moveSiblings(path);
    const qsizetype index = siblings.indexOf(path);
    if (index < 0)
        return 0;
    return (index > 0 ? 1 : 0) | (index + 1 < siblings.size() ? 2 : 0);
}

void AppController::moveBeside(const QString &path, const QString &target)
{
    const QStringList siblings = moveSiblings(path);
    const qsizetype from = siblings.indexOf(path);
    const qsizetype to = siblings.indexOf(target);
    if (from >= 0 && to >= 0 && from != to)
        moveBy(path, int(to - from));
}

void AppController::moveBy(const QString &path, int delta)
{
    if (!m_library)
        return;
    const bool ok = attempt([&] {
        if (inNotebookList(path)) {
            library().move_notebook(toStd(path), delta, toStd(treeFocus()));
            return;
        }
        const QStringList siblings = moveSiblings(path);
        const qsizetype index = siblings.indexOf(path);
        const qsizetype target = index + delta;
        if (index >= 0 && target >= 0 && target < siblings.size())
            library().move_to(toStd(path), toStd(parentOf(path)), int(target));
    });
    if (ok)
        refreshTree();
}

void AppController::onCanvasEdited()
{
    if (!m_active.canvas || m_active.canvas->revision() == m_active.savedRevision)
        return;
    setDirty(true);
    if (m_library && library().can_redo_sheets()) {
        library().drop_sheet_redo(m_active.canvas->engine());
        updatePageSteps();
    }
    // Writing on a preview keeps its tab.
    keepTab(currentPage());
    if (autosaveDelay() > 0) {
        m_saveTimer.start();
        if (!m_checkpointTimer.isActive())
            m_checkpointTimer.start(qMax(10000, 2 * autosaveDelay()));
    }
}

void AppController::setDirty(bool dirty)
{
    if (dirty == m_active.dirty)
        return;
    m_active.dirty = dirty;
    Q_EMIT unsavedChanged();
}

void AppController::setAutosaveDelay(int ms)
{
    if (ms == autosaveDelay())
        return;
    m_saveTimer.setInterval(ms);
    QSettings().setValue(u"saving/delay"_s, ms);
    if (ms > 0 && m_active.dirty) {
        m_saveTimer.start();
    } else if (ms <= 0) {
        m_saveTimer.stop();
        m_checkpointTimer.stop();
    }
    Q_EMIT autosaveDelayChanged();
}

void AppController::save(bool tell)
{
    if (currentPage().isEmpty())
        return;
    if (m_active.canvas)
        m_active.canvas->commitTextDraft();
    m_tellSaved = tell;
    queueSave();
    // Nothing to write, or it couldn't even start.
    if (!m_savePoll.isActive() && std::exchange(m_tellSaved, false) && !m_active.dirty)
        Q_EMIT notice(tr("Saved."));
}

void AppController::setSaveError(Pane &pane, const QString &error)
{
    if (pane.saveError == error)
        return;
    pane.saveError = error;
    Q_EMIT saveFailedChanged();
}

void AppController::showSaveProblem()
{
    if (m_active.saveError.isEmpty() && !m_other.saveError.isEmpty())
        activate(m_other.canvas);
    if (!m_active.saveError.isEmpty())
        Q_EMIT saveBlocked(currentTitle(), m_active.saveError);
}

void AppController::saveNow()
{
    if (m_active.canvas)
        m_active.canvas->finishTextEditing();
    queueSave();
}

bool AppController::flushPage()
{
    saveNow();
    finishSaves();
    if (m_active.dirty)
        Q_EMIT saveBlocked(currentTitle(), m_active.saveError);
    return !m_active.dirty;
}

void AppController::discardChanges()
{
    if (!m_library || !m_active.canvas)
        return;
    m_recognitionUnsaved = false;
    setDirty(false);
    setSaveError(m_active, {});
    const QString page = currentPage();
    if (!QFileInfo::exists(pageFile(page)) || !reload(m_active, page)) {
        library().close_page();
        unloadPage();
    }
}

bool AppController::reload(Pane &pane, const QString &page)
{
    CanvasEngine &engine = pane.canvas->engine();
    const View view = viewOf(engine);
    if (!attempt([&] { library().load_into(toStd(page), engine); }))
        return false;
    engine.set_view(view.zoom, view.x, view.y);
    pane.canvas->documentReplaced();
    pane.savedRevision = pane.canvas->revision();
    return true;
}

QString AppController::pageFile(const QString &page) const
{
    return page.isEmpty() ? QString() : toQ(library().page_file(toStd(page)));
}

bool AppController::prepareClose()
{
    if (!flushPage())
        return false;
    if (m_other.dirty) {
        InkCanvas *back = m_active.canvas;
        activate(m_other.canvas);
        if (!flushPage())
            return false;
        activate(back);
    }
    return true;
}

void AppController::queueSave()
{
    m_saveTimer.stop();
    m_checkpointTimer.stop();
    if ((!m_active.dirty && !m_recognitionUnsaved) || !m_library || !m_active.canvas)
        return;
    // A PDF written on directly shows its text boxes in every reader, laid out as here.
    const QByteArray texts = isPdf(currentPage())
        ? textInPlace(m_active.canvas->engine())
        : QByteArray();
    if (attempt([&] { library().save_from(m_active.canvas->engine(), bytes(texts), m_active.dirty); })) {
        m_active.savedRevision = m_active.canvas->revision();
        setDirty(false);
        m_recognitionUnsaved = false;
        // Written on the saving thread; pollSaves follows up once it is on disk.
        m_savePoll.start();
    }
}

void AppController::pollSaves()
{
    if (!m_library) {
        m_savePoll.stop();
        return;
    }
    // Asked before taking, so a save finishing in between is not missed.
    const bool busy = library().saving();
    const rust::Vec<SavedPage> saved = library().take_saved();
    for (const SavedPage &s : saved) {
        const QString page = toQ(s.path);
        if (!s.error.empty()) {
            // Handwriting read for search is read again when needed.
            if (!s.edited)
                continue;
            const QString error = toQ(s.error);
            // Tried again every half minute: said once, and whenever saving was asked for.
            if (std::exchange(m_tellSaved, false) || (m_active.saveError != error && m_other.saveError != error))
                Q_EMIT errorOccurred(tr("Could not save %1: %2").arg(displayName(page), error));
            if (page == currentPage()) {
                setDirty(true);
                setSaveError(m_active, error);
            } else if (page == otherPage()) {
                m_other.dirty = true;
                setSaveError(m_other, error);
            }
            m_retryTimer.start();
            continue;
        }
        // An earlier save of the same page may have failed; this one holds everything.
        if (s.edited && page == currentPage())
            setSaveError(m_active, {});
        else if (s.edited && page == otherPage())
            setSaveError(m_other, {});
        if (s.edited && page == currentPage() && m_active.canvas && m_active.canvas->revision() == m_active.savedRevision)
            setDirty(false);
        else if (s.edited && page == otherPage())
            m_other.dirty = false;
        if (library().take_conflict())
            Q_EMIT notice(tr("Another device changed this page. Its version was kept beside it: the menu of that copy compares or combines them."));
        if (m_search) {
            (*m_search)->reindex(s.path);
            m_indexTimer.start();
        }
        // Lines still queued are not prepared again; the rest follow once they are read.
        if (page == currentPage() && recognizerKind() != u"off" && m_recognizer->pending() == 0)
            m_recognizeTimer.start();
    }
    // An atomic save replaces the file, which ends the watch on it.
    if (!saved.empty())
        QTimer::singleShot(0, this, &AppController::renewWatch);
    if (busy)
        return;
    m_savePoll.stop();
    if (std::exchange(m_tellSaved, false))
        Q_EMIT notice(tr("Saved."));
}

void AppController::finishSaves()
{
    if (!m_library)
        return;
    library().wait_saved();
    pollSaves();
}

void AppController::onFileChanged(const QString &file)
{
    if (!m_library || !m_active.canvas)
        return;
    const bool parked = file == pageFile(otherPage());
    Pane &pane = parked ? m_other : m_active;
    const QString page = parked ? otherPage() : currentPage();
    if (!pane.canvas || file != pageFile(page))
        return;
    finishSaves();
    if (!library().changed_on_disk(toStd(page))) {
        QTimer::singleShot(0, this, &AppController::renewWatch);
        return;
    }
    // Not checked again: a change that can't be taken over now would come back forever.
    QTimer::singleShot(0, this, &AppController::rewatch);
    if (pane.canvas->engine().is_drawing()) {
        QTimer::singleShot(150, this, [this, file] { onFileChanged(file); });
        return;
    }
    if (!parked)
        pane.canvas->finishTextEditing();
    if (pane.dirty) {
        // The writer preserves the incoming file before replacing it.
        if (!parked)
            queueSave();
        return;
    }
    if (parked)
        library().swap_open();
    const bool ok = reload(pane, page);
    if (parked)
        library().swap_open();
    if (!ok)
        return;
    if (!parked)
        m_recognitionUnsaved = false;
    Q_EMIT notice(tr("Page updated from another device."));
}

QString AppController::pdfProblem() const
{
    return toQ(pdf_support_problem());
}

QString AppController::importPdf(const QString &fileOrUrl, bool annotate, const QString &folder)
{
    if (!m_library || !ensureFolder(folder))
        return {};
    const QString file = readableOrError(fileOrUrl);
    if (file.isEmpty())
        return {};
    const QString path =
        resultOf([&] { return toQ(library().import_pdf(toStd(folder), toStd(file), annotate)); });
    if (path.isEmpty())
        return {};
    openInNewTab(path);
    Q_EMIT revealRequested(path);
    refreshIndex();
    Q_EMIT notice(annotate ? tr("PDF added. Your ink is saved into the PDF itself.")
                           : tr("PDF imported as a page."));
    return path;
}

void AppController::importNotes(const QString &fileOrUrl)
{
    if (!m_library || m_importing)
        return;
    const QString file = readableOrError(fileOrUrl);
    if (file.isEmpty())
        return;
    m_importing = true;
    Q_EMIT importingChanged();
    Q_EMIT notice(tr("Importing %1…").arg(PlatformFiles::displayName(fileOrUrl)));
    m_importer->start(toStd(file));
    m_importPoll.start();
}

void AppController::pollImport()
{
    if (m_importer->busy())
        return;
    m_importPoll.stop();
    m_importing = false;
    Q_EMIT importingChanged();
    const ImportSummary summary = m_importer->summary();
    if (!summary.ready) {
        m_importer->discard();
        if (!summary.error.empty())
            Q_EMIT errorOccurred(toQ(summary.error));
        return;
    }
    const QString kind = toQ(summary.kind);
    const QString location = kind == u"notebook" ? defaultNotebookLocation()
                             : kind == u"section" ? notebookOf(currentPage())
                                                  : defaultPageFolder();
    Q_EMIT importReady(kind, toQ(summary.name), int(summary.pages), int(summary.sections), location);
}

void AppController::finishImport(const QString &folder, const QString &name)
{
    if (!m_library || !ensureFolder(folder))
        return cancelImport();
    ImportResult result;
    if (!attempt([&] { result = library().finish_import(*m_importer, toStd(folder), toStd(name)); }))
        return;
    const QString root = toQ(result.root);
    if (!notebookName(root).isEmpty())
        expand(root);
    refreshTree();
    refreshIndex();
    if (!result.page.empty())
        openInNewTab(toQ(result.page));
    locate(root);
    const QString warnings = toQ(result.warnings);
    const QString place = tr("Imported “%1” into %2.").arg(root.section(u'/', -1), placeLabel(folder));
    Q_EMIT notice(warnings.isEmpty() ? place : place + u' ' + warnings);
}

void AppController::cancelImport()
{
    m_importer->discard();
}

bool AppController::exportPdf(const QString &fileOrUrl)
{
    if (!m_library || !m_active.canvas)
        return false;
    const QString target = PlatformFiles::writable(fileOrUrl);
    m_active.canvas->finishTextEditing();
    const QByteArray overlay = textForExport(m_active.canvas->engine());
    const bool ok = attempt([&] { library().export_pdf(toStd(target), m_active.canvas->engine(), bytes(overlay)); })
        && deliverPdf(target, fileOrUrl);
    if (ok)
        Q_EMIT notice(tr("Exported to %1").arg(PlatformFiles::displayName(fileOrUrl)));
    return ok;
}

int AppController::exportedPages()
{
    if (!m_library || !m_active.canvas || currentPage().isEmpty())
        return 0;
    // Four values per page.
    return static_cast<int>(library().export_areas(m_active.canvas->engine()).size() / 4);
}

bool AppController::writePictures(int first, int last, const std::function<QString(int)> &target)
{
    m_active.canvas->finishTextEditing();
    const QByteArray overlay = textForExport(m_active.canvas->engine());
    const rust::Vec<double> areas = library().export_areas(m_active.canvas->engine());
    std::optional<rust::Box<PrintJob>> job;
    if (!attempt([&] { job.emplace(library().print_job(m_active.canvas->engine(), bytes(overlay))); }))
        return false;
    const int count = qMin(int((*job)->print_page_count()), int(areas.size() / 4));
    for (int i = qMax(0, first); i <= last && i < count; ++i) {
        // 200 dpi (document units are 1/96 inch), but no side longer than most programs open.
        const QSizeF size(areas[i * 4 + 2], areas[i * 4 + 3]);
        const double scale = qMin(200.0 / 96.0, 12000.0 / qMax(size.width(), size.height()));
        const int w = qMax(1, qRound(size.width() * scale));
        const int h = qMax(1, qRound(size.height() * scale));
        bool saved = false;
        const bool drawn = attempt([&] {
            const rust::Vec<std::uint8_t> pixels = (*job)->print_page_pixels(std::size_t(i), w, h);
            const QImage image(pixels.data(), w, h, w * 4, QImage::Format_RGBA8888_Premultiplied);
            saved = image.convertToFormat(QImage::Format_RGB888).save(target(i), "PNG");
        });
        if (!drawn)
            return false;
        if (!saved) {
            Q_EMIT errorOccurred(tr("The picture couldn't be saved there."));
            return false;
        }
    }
    return true;
}

bool AppController::exportPicture(const QString &fileOrUrl, int sheet)
{
    const int count = exportedPages();
    if (count == 0)
        return false;
    const QString file = PlatformFiles::writable(fileOrUrl);
    if (sheet >= 0 || count == 1) {
        const int page = qBound(0, sheet, count - 1);
        if (!writePictures(page, page, [&](int) { return file; }))
            return false;
        if (!PlatformFiles::deliver(file, fileOrUrl)) {
            Q_EMIT errorOccurred(tr("The picture couldn't be saved there."));
            return false;
        }
        Q_EMIT notice(tr("Exported to %1").arg(PlatformFiles::displayName(fileOrUrl)));
        return true;
    }
    const QFileInfo info(file);
    const QString stem = info.path() + u'/' + info.completeBaseName();
    const int digits = int(QString::number(count).size());
    const auto name = [&](int i) { return u"%1-%2.png"_s.arg(stem).arg(i + 1, digits, 10, QChar(u'0')); };
    // The save dialog only asked about the name without a number.
    for (int i = 0; i < count; ++i) {
        if (QFileInfo::exists(name(i))) {
            Q_EMIT errorOccurred(tr("%1 is there already. Choose another name.").arg(QFileInfo(name(i)).fileName()));
            return false;
        }
    }
    if (!writePictures(0, count - 1, name))
        return false;
    Q_EMIT notice(tr("Exported %n picture(s).", nullptr, count));
    return true;
}

bool AppController::canShare() const
{
    return PlatformFiles::canShare();
}

void AppController::sharePage(bool asPdf)
{
    if (exportedPages() == 0)
        return;
    QString name = currentTitle();
    static const QRegularExpression unsafe(u"[\\\\/:*?\"<>|]"_s);
    name.replace(unsafe, u"_"_s);
    const QString file = PlatformFiles::shareFolder() + u'/' + name + (asPdf ? u".pdf"_s : u".png"_s);
    if (asPdf) {
        m_active.canvas->finishTextEditing();
        const QByteArray overlay = textForExport(m_active.canvas->engine());
        if (!attempt([&] { library().export_pdf(toStd(file), m_active.canvas->engine(), bytes(overlay)); }))
            return;
    } else {
        const int page = qBound(0, m_active.canvas->currentSheet(), exportedPages() - 1);
        if (!writePictures(page, page, [&](int) { return file; }))
            return;
    }
    if (!PlatformFiles::share(file, asPdf ? u"application/pdf"_s : u"image/png"_s))
        Q_EMIT errorOccurred(tr("The page couldn't be shared."));
}

bool AppController::deliverPdf(const QString &written, const QString &fileOrUrl)
{
    if (PlatformFiles::deliver(written, fileOrUrl))
        return true;
    Q_EMIT errorOccurred(tr("The PDF couldn't be saved there."));
    return false;
}

bool AppController::exportFolder(const QString &folder, const QString &fileOrUrl)
{
    if (!m_library || !m_active.canvas)
        return false;
    m_active.canvas->finishTextEditing();
    if (!prepareClose())
        return false;
    rust::Vec<rust::String> pages;
    if (!attempt([&] { pages = library().pages_in(toStd(folder)); }))
        return false;
    if (pages.empty()) {
        Q_EMIT errorOccurred(tr("There are no pages in “%1” to export.").arg(displayName(folder)));
        return false;
    }
    const QTemporaryDir dir;
    if (!dir.isValid())
        return false;
    // Aside of the open page, which keeps its undo steps and place.
    rust::Box<CanvasEngine> engine = new_canvas_engine();
    rust::Vec<rust::String> parts;
    bool ok = true;
    for (const rust::String &page : pages) {
        const QString part = dir.filePath(u"%1.pdf"_s.arg(parts.size()));
        ok = attempt([&] {
            library().open_aside(page, *engine);
            const auto back = qScopeGuard([this] { library().close_aside(); });
            library().export_pdf(toStd(part), *engine, bytes(textForExport(*engine)));
        });
        if (!ok)
            break;
        parts.push_back(toStd(part));
    }
    const QString target = PlatformFiles::writable(fileOrUrl);
    ok = ok && attempt([&] { merge_pdf_files(std::move(parts), toStd(target)); })
         && deliverPdf(target, fileOrUrl);
    if (ok)
        Q_EMIT notice(tr("Exported %n page(s) to %1", "", int(pages.size())).arg(PlatformFiles::displayName(fileOrUrl)));
    return ok;
}

void AppController::setTreeFilter(int flags)
{
    // Showing nothing at all would look like an empty library.
    if (!(flags & 7))
        flags |= 3;
    if (flags == treeFilter())
        return;
    (m_notebookView ? m_notebookFilter : m_treeFilter) = flags;
    m_keepVisible.clear();
    QSettings().setValue(m_notebookView ? u"tree/notebookFilter"_s : u"tree/filter"_s,
                         flags);
    Q_EMIT treeViewChanged();
    refreshTree();
}

void AppController::setNotebookView(bool on)
{
    if (on == m_notebookView)
        return;
    m_notebookView = on;
    QSettings().setValue(u"tree/notebooks"_s, on);
    Q_EMIT treeViewChanged();
    refreshTree();
}

void AppController::setTreeFocus(const QString &folder)
{
    QString &focus = m_notebookView ? m_notebookFocus : m_folderFocus;
    if (folder == focus)
        return;
    focus = folder;
    const QString key = m_notebookView ? u"tree/notebookFocus"_s : u"tree/focus"_s;
    if (folder.isEmpty())
        QSettings().remove(key);
    else
        QSettings().setValue(key, folder);
    if (m_notebookView && !folder.isEmpty()) {
        // Its sections show open, as they do in the notebook list.
        expand(folder);
    }
    Q_EMIT treeViewChanged();
    refreshTree();
}

void AppController::collapseAll()
{
    m_expanded.clear();
    storeExpanded();
    refreshTree();
}

void AppController::clearRecent()
{
    if (m_library && attempt([&] { library().clear_recent(); }))
        refreshTree();
}

void AppController::expandAll()
{
    // A level at a time: deeper folders only appear once their parent is open.
    for (int depth = 0; depth < 64; ++depth) {
        bool more = false;
        for (const NotebookModel::Row &row : m_tree.rows()) {
            if (!row.quick && row.isFolder && row.hasChildren && !row.expanded) {
                m_expanded.insert(row.path);
                more = true;
            }
        }
        if (!more)
            break;
        refreshTree();
    }
    storeExpanded();
}

void AppController::locate(const QString &path)
{
    if (!m_library || path.isEmpty())
        return;
    if (!m_notebookView || notebookOf(path).isEmpty()) {
        reveal(path);
        return;
    }
    if (!inside(path, m_notebookFocus))
        setTreeFocus(QString());
    expandTo(path);
    refreshTree();
    Q_EMIT revealRequested(path);
}

void AppController::setPinned(const QString &path, bool pinned)
{
    if (m_library && attempt([&] { library().set_pinned(toStd(path), pinned); }))
        refreshTree();
}

void AppController::reveal(const QString &path)
{
    if (!m_library)
        return;
    setNotebookView(false);
    if (!inside(path, m_folderFocus))
        setTreeFocus(QString());
    expandTo(path);
    refreshTree();
    Q_EMIT revealRequested(path);
}

namespace {
/// Documents, pictures, sound and video. Everything else asks: no list of programs is ever complete.
bool isKnownDocument(const QString &file)
{
    static const QStringList kinds{
        u"pdf"_s, u"png"_s, u"jpg"_s, u"jpeg"_s, u"gif"_s, u"webp"_s, u"bmp"_s, u"svg"_s, u"tif"_s, u"tiff"_s,
        u"heic"_s, u"txt"_s, u"md"_s, u"csv"_s, u"tex"_s, u"bib"_s, u"doc"_s, u"docx"_s, u"odt"_s, u"rtf"_s,
        u"xls"_s, u"xlsx"_s, u"ods"_s, u"ppt"_s, u"pptx"_s, u"odp"_s, u"epub"_s, u"mp3"_s, u"m4a"_s, u"ogg"_s,
        u"opus"_s, u"wav"_s, u"flac"_s, u"mp4"_s, u"mkv"_s, u"webm"_s, u"mov"_s};
    return kinds.contains(QFileInfo(file).suffix().toLower());
}
}

void AppController::openExternally(const QString &path, bool confirmed)
{
    if (!m_library)
        return;
    finishSaves();
    const QString file = toQ(library().absolute_path(toStd(path)));
    if (!confirmed && !isKnownDocument(file)) {
        Q_EMIT openProgramRequested(path, QFileInfo(file).fileName());
        return;
    }
    if (!QDesktopServices::openUrl(QUrl::fromLocalFile(file)))
        Q_EMIT errorOccurred(tr("No program is set up to open %1.").arg(QFileInfo(file).fileName()));
}

void AppController::showInFolder(const QString &path)
{
    if (!m_library)
        return;
    const QFileInfo info(toQ(library().absolute_path(toStd(path))));
    const QString folder = info.isDir() ? info.absoluteFilePath() : info.absolutePath();
    QDesktopServices::openUrl(QUrl::fromLocalFile(folder));
}

QString AppController::fileName(const QString &fileOrUrl) const
{
    return PlatformFiles::displayName(fileOrUrl);
}

#if defined(Q_OS_WIN)
namespace {
/// Whether the installer listed Ductus among the programs for a file type, for this user or for all.
bool registeredIn(const QString &root)
{
    return QSettings(root + u"\\Software\\RegisteredApplications"_s, QSettings::NativeFormat).contains(u"Ductus"_s);
}
}

bool AppController::canChooseDefaultApp() const
{
    return registeredIn(u"HKEY_CURRENT_USER"_s) || registeredIn(u"HKEY_LOCAL_MACHINE"_s);
}

void AppController::openDefaultApps()
{
    const QString list = registeredIn(u"HKEY_CURRENT_USER"_s) ? u"registeredAppUser"_s : u"registeredAppMachine"_s;
    QDesktopServices::openUrl(QUrl(u"ms-settings:defaultapps?%1=Ductus"_s.arg(list)));
}
#else
bool AppController::canChooseDefaultApp() const
{
    return false;
}

void AppController::openDefaultApps() {}
#endif

QString AppController::openFile(const QString &fileOrUrl)
{
    if (!m_library)
        return {};
    const QString readable = readableOrError(fileOrUrl);
    if (readable.isEmpty())
        return {};
    const QFileInfo info(readable);
    const QString suffix = info.suffix().toLower();
    if (can_import(toStd(readable))) {
        importNotes(fileOrUrl);
        return {};
    }
    if (suffix != u"pdf" && suffix != u"svg") {
        Q_EMIT errorOccurred(
            tr("Ductus opens notes pages (.svg), PDFs, and Xournal++, Rnote and OneNote files."));
        return {};
    }
    // Other drawings (when Ductus opens every .svg) would be saved over as pages.
    if (suffix == u"svg" && !is_page(toStd(readable))) {
        Q_EMIT errorOccurred(tr("%1 isn't a Ductus page.").arg(PlatformFiles::displayName(fileOrUrl)));
        return {};
    }
    const QString root = QFileInfo(libraryPath()).canonicalFilePath() + u'/';
    const QString file = info.canonicalFilePath();
    if (file.startsWith(root)) {
        QString rel = file.mid(root.size());
        if (suffix == u"svg")
            rel.chop(4);
        openInNewTab(rel);
        return {};
    }
    if (suffix == u"pdf")
        return u"pdf"_s;
    const QString folder = defaultPageFolder();
    QString path;
    if (ensureFolder(folder))
        attempt([&] { path = toQ(library().import_page(toStd(folder), toStd(info.absoluteFilePath()))); });
    if (!path.isEmpty()) {
        openInNewTab(path);
        Q_EMIT revealRequested(path);
        Q_EMIT notice(tr("Page copied into %1.").arg(placeLabel(folder)));
    }
    return {};
}

void AppController::refreshIndex()
{
    if (!m_search)
        return;
    (*m_search)->refresh();
    m_indexTimer.start();
}

void AppController::pollIndex()
{
    if (!m_search) {
        m_indexTimer.stop();
        return;
    }
    const bool indexing = (*m_search)->indexing();
    const std::size_t scans = (*m_search)->scans_left();
    const bool busy = indexing || scans > 0;
    const rust::Vec<std::uint64_t> p = (*m_search)->index_progress();
    QString status;
    if (indexing && p.size() == 2 && p[1] > 0)
        status = tr("Indexing %1 of %2 files…").arg(p[0]).arg(p[1]);
    else if (indexing)
        status = tr("Indexing…");
    else if (const QString error = toQ((*m_search)->index_error()); !error.isEmpty())
        status = tr("Search index: %1").arg(error);
    else if (scans > 0)
        status = tr("Reading scanned pages, %1 left…").arg(scans);
    else if (const QString error = toQ((*m_search)->scan_error()); !error.isEmpty())
        status = tr("Some scanned pages couldn't be read: %1").arg(error);
    // Also once when done: a quick job may finish between two polls, and open results go stale.
    if (busy != m_indexing || status != m_indexStatus || !busy) {
        m_indexing = busy;
        m_indexStatus = status;
        Q_EMIT indexStatusChanged();
    }
    if (!busy)
        m_indexTimer.stop();
}

QVariantList AppController::search(const QString &query, const QString &scope, int limit)
{
    QVariantList out;
    const bool todos = scope == u"todos";
    if (!m_search || (query.trimmed().isEmpty() && !todos))
        return out;
    const bool onPage = scope == u"page";
    if (onPage && currentPage().isEmpty())
        return out;
    // What was just written is found once this save is indexed.
    if ((onPage || todos) && (m_active.dirty || m_recognitionUnsaved)) {
        saveNow();
        finishSaves();
    }
    const rust::Vec<SearchHit> hits = (*m_search)->search(toStd(query), toStd(scope), toStd(currentPage()),
                                                          static_cast<std::size_t>(limit));
    return hitRows(hits);
}

QVariantList AppController::hitRows(const rust::Vec<SearchHit> &hits) const
{
    QVariantList out;
    for (const SearchHit &h : hits) {
        QString snippet = toQ(h.snippet).toHtmlEscaped();
        snippet.replace(QChar(1), u"<b>"_s).replace(QChar(2), u"</b>"_s);
        // A notebook's own name tells more than the folders it is kept in.
        const QString path = toQ(h.path);
        QString location = toQ(h.location);
        const QString notebook = notebookOf(path);
        if (!notebook.isEmpty() && notebook != path) {
            const QString section = parentOf(path).mid(notebook.size() + 1);
            location = notebookName(notebook);
            if (!section.isEmpty())
                location += u" › "_s + QString(section).replace(u'/', u" › "_s);
        }
        out.append(QVariantMap{
            {u"path"_s, path},
            {u"title"_s, toQ(h.title)},
            {u"location"_s, location},
            {u"kind"_s, toQ(h.kind)},
            {u"page"_s, static_cast<qint64>(h.page)},
            {u"x"_s, h.x},
            {u"y"_s, h.y},
            {u"w"_s, h.w},
            {u"h"_s, h.h},
            {u"snippet"_s, snippet},
            {u"similar"_s, h.similar},
        });
    }
    return out;
}

QVariantList AppController::tags(const QString &start, bool onPage)
{
    QVariantList out;
    if (!m_search || (onPage && currentPage().isEmpty()))
        return out;
    for (const TagRow &t : (*m_search)->tags(toStd(start), onPage ? toStd(currentPage()) : std::string()))
        out.append(QVariantMap{{u"tag"_s, u'#' + toQ(t.name)},
                               {u"pages"_s, static_cast<int>(t.pages)}});
    return out;
}

QVariantList AppController::pagesNamed(const QString &query)
{
    return m_search ? hitRows((*m_search)->pages_named(toStd(query), 200)) : QVariantList();
}

int AppController::pdfPages(const QString &path) const
{
    return m_library ? int(pdf_page_count(toStd(pageFile(path)))) : 0;
}

QString AppController::linkUrl(const QString &page, const QString &target, int sheet) const
{
    return m_library ? toQ(library().link_url(toStd(page), toStd(target), sheet)) : QString();
}

QStringList AppController::missingLinks(const QString &page, const QString &markdown) const
{
    QStringList out;
    if (m_library) {
        for (const rust::String &url : library().missing_links(toStd(page), toStd(markdown)))
            out << toQ(url);
    }
    return out;
}

void AppController::followLink(const QString &page, const QString &url)
{
    if (!m_library || !m_active.canvas)
        return;
    const LinkTarget target = library().link_target(toStd(page), toStd(url));
    const QString path = toQ(target.path);
    if (target.kind == "web") {
        Q_EMIT webLinkRequested(path);
    } else if (target.kind == "missing") {
        if (target.trash_id.empty())
            Q_EMIT notice(tr("“%1” no longer exists.").arg(displayName(path)));
        else
            Q_EMIT linkInTrash(displayName(path), toQ(target.trash_id));
    } else if (target.kind == "page") {
        if (path != currentPage())
            openPage(path);
        if (path == currentPage() && target.sheet >= 0)
            m_active.canvas->focusSheet(target.sheet);
    }
}

void AppController::openWebLink(const QString &url)
{
    const QUrl address(url);
    static const QStringList schemes{u"http"_s, u"https"_s, u"mailto"_s};
    if (schemes.contains(address.scheme().toLower()) && !QDesktopServices::openUrl(address))
        Q_EMIT errorOccurred(tr("No program is set up to open %1.").arg(url));
}

rust::Vec<rust::String> AppController::linkedPages(const QString &path)
{
    return m_search ? (*m_search)->linked_pages(library(), toStd(path)) : rust::Vec<rust::String>();
}

void AppController::relinkPages(const rust::Vec<rust::String> &pages, const QString &from, const QString &to)
{
    auto relink = [&](CanvasEngine &engine, const QString &before, const QString &page) {
        if (!engine.follow_move(toStd(before), toStd(page), toStd(from), toStd(to)))
            return;
        const bool pdf = isPdf(page);
        const QByteArray texts = pdf ? textInPlace(engine) : QByteArray();
        library().save_from(engine, bytes(texts), true);
        m_savePoll.start();
    };
    for (const rust::String &linked : pages) {
        const QString before = toQ(linked);
        const QString page = moved(before, from, to);
        attempt([&] {
            if (page == currentPage()) {
                library().relink_sheets(toStd(before), toStd(page), toStd(from), toStd(to));
                relink(m_active.canvas->engine(), before, page);
                m_active.canvas->textsRewritten();
                m_active.savedRevision = m_active.canvas->revision();
            } else if (page == otherPage()) {
                library().swap_open();
                const auto back = qScopeGuard([this] { library().swap_open(); });
                library().relink_sheets(toStd(before), toStd(page), toStd(from), toStd(to));
                relink(m_other.canvas->engine(), before, page);
                m_other.canvas->textsRewritten();
                m_other.savedRevision = m_other.canvas->revision();
            } else {
                rust::Box<CanvasEngine> engine = new_canvas_engine();
                library().open_aside(toStd(page), *engine);
                const auto back = qScopeGuard([this] { library().close_aside(); });
                relink(*engine, before, page);
            }
        });
    }
    finishSaves();
}

void AppController::openSearchHit(const QVariantMap &hit)
{
    if (!m_active.canvas)
        return;
    const QString path = hit.value(u"path"_s).toString();
    if (path != currentPage())
        openPage(path);
    if (path != currentPage())
        return;
    const double w = hit.value(u"w"_s).toDouble();
    if (w >= 0) {
        m_active.canvas->focusDocRect(QRectF(hit.value(u"x"_s).toDouble(),
                                      hit.value(u"y"_s).toDouble(), w,
                                      hit.value(u"h"_s).toDouble()));
    } else {
        m_active.canvas->focusSheet(hit.value(u"page"_s).toInt());
    }
}

namespace {
/// Tests: every line reads as this text.
QString testRecognizer()
{
#ifdef DUCTUS_TEST_HOOKS
    const QString fixed = qEnvironmentVariable("DUCTUS_TEST_RECOGNIZER");
    if (!fixed.isEmpty())
        return u"fixed:"_s + fixed;
#endif
    return {};
}
}

QString AppController::recognizerKind() const
{
    if (const QString fixed = testRecognizer(); !fixed.isEmpty())
        return fixed;
    return QSettings().value(u"hwr/search"_s, false).toBool() ? u"builtin"_s
                                                                            : u"off"_s;
}

void AppController::recognizeNow()
{
    if (recognizerKind() == u"off") {
        Q_EMIT notice(tr("Turn on reading handwriting for search in Settings › Handwriting first."));
        return;
    }
    saveNow();
    recognizeOpenPage();
}

void AppController::readScans()
{
    if (!m_search)
        return;
    QString kind = recognizerKind();
    if (kind == u"builtin" && !missingTextModel().isEmpty())
        kind = u"off"_s;
    applyProcessorShare();
    (*m_search)->read_scans(toStd(kind), toStd(Models::dir()), toStd(Models::languages()));
    m_indexTimer.start();
}

void AppController::recognizeOpenPage()
{
    if (!m_library || !m_active.canvas)
        return;
    const QString kind = recognizerKind();
    if (kind == u"off")
        return;
    if (kind == u"builtin" && !missingTextModel().isEmpty()) {
        setRecognitionStatus(tr("Download a handwriting model in Settings › Handwriting."));
        return;
    }
    applyProcessorShare();
    // "text" reads with the models of all chosen languages.
    m_recognizer->configure(toStd(kind), toStd(Models::dir()), "text");
    const QString lang = Models::languages();
    if (library().queue_recognition(m_active.canvas->engine(), *m_recognizer, toStd(lang)) > 0)
        m_recognitionPoll.start();
    pollRecognition();
}

QString AppController::missingTextModel() const
{
    for (const QString &id : Models::textModels(Models::languages())) {
        if (!Models::installed(id))
            return id;
    }
    return {};
}

void AppController::convertSelection(const QString &kind)
{
    if (!m_active.canvas || m_converting)
        return;
    const bool math = kind == u"math";
    if (kind == u"page")
        m_active.canvas->selectAll();
    // "text" reads with the models of all chosen languages.
    const QString model = math ? u"math"_s : u"text"_s;
    QString recognizer = testRecognizer();
    if (recognizer.isEmpty()) {
        recognizer = u"builtin"_s;
        const QString missing = math ? (Models::installed(model) ? QString() : model) : missingTextModel();
        if (!missing.isEmpty()) {
            Q_EMIT modelsNeeded(missing);
            return;
        }
    }
    applyProcessorShare();
    rust::Vec<LineJob> jobs = m_active.canvas->engine().selection_jobs(math);
    if (jobs.empty()) {
        Q_EMIT notice(tr("Select some handwriting first."));
        return;
    }
    m_conversionCanvas = m_active.canvas;
    m_conversionGeneration = m_active.canvas->documentGeneration();
    m_conversionRevision = m_active.canvas->revision();
    m_conversionSelection = toQ(m_active.canvas->engine().selected_ink_ids());
    m_convertMath = math;
    m_converting = true;
    Q_EMIT convertingChanged();
    Q_EMIT notice(tr("Reading the handwriting…"));
    m_converter->start(toStd(recognizer), toStd(Models::dir()), toStd(model), toStd(Models::languages()),
                          std::move(jobs));
    m_convertPoll.start();
}

void AppController::pollConversion()
{
    const ConvertState state = m_converter->state();
    if (state.busy)
        return;
    m_convertPoll.stop();
    m_converting = false;
    Q_EMIT convertingChanged();
    const QString error = toQ(state.error);
    if (!error.isEmpty())
        Q_EMIT errorOccurred(tr("The handwriting couldn't be read: %1").arg(error));
    else if (!m_active.canvas || m_active.canvas != m_conversionCanvas
             || m_active.canvas->documentGeneration() != m_conversionGeneration
             || m_active.canvas->revision() != m_conversionRevision || m_active.canvas->engine().is_drawing()
             || toQ(m_active.canvas->engine().selected_ink_ids()) != m_conversionSelection)
        Q_EMIT notice(tr("The page or selection changed. Your handwriting was left intact."));
    else if (!m_active.canvas->replaceInk(toQ(state.result), m_convertMath, toQ(state.strokes)))
        Q_EMIT notice(tr("No handwriting was recognized."));
}

void AppController::setRecognitionStatus(const QString &status)
{
    if (status != m_recognitionStatus) {
        m_recognitionStatus = status;
        Q_EMIT recognitionStatusChanged();
    }
}

void AppController::pollRecognition()
{
    if (!m_library)
        return;
    // Counted before taking results, so a line finishing in between is not lost.
    const std::size_t left = m_recognizer->pending();
    const rust::Vec<RecognitionResult> results = m_recognizer->take_results();
    bool openPageChanged = false;
    for (const RecognitionResult &r : results) {
        bool open = false;
        attempt([&] {
            open = library().apply_recognition(r.page, r.key, r.text, r.x, r.y, r.w, r.h, r.lang);
        });
        // Other pages are reindexed once written.
        if (open)
            openPageChanged = true;
        else
            m_savePoll.start();
    }
    // The text is stored with the page (and indexed when it is saved) once the batch is read:
    // saving a big page per line kept the interface busy. Unsaved ink waits for the user's save.
    if (openPageChanged)
        m_recognitionUnsaved = true;
    if (left == 0 && m_recognitionUnsaved && (!m_active.dirty || autosaveDelay() > 0))
        queueSave();
    const QString error = toQ(m_recognizer->last_error());
    if (left > 0)
        setRecognitionStatus(tr("Reading handwriting: %n line(s) left", nullptr, int(left)));
    else
        setRecognitionStatus(error.isEmpty() ? QString() : tr("Handwriting: %1").arg(error));
    if (left == 0)
        m_recognitionPoll.stop();
}

void AppController::setFullScreen(QWindow *window, bool fullScreen, bool maximized)
{
    if (!window)
        return;
    const Qt::WindowStates normal = maximized ? Qt::WindowMaximized : Qt::WindowNoState;
#ifdef Q_OS_WIN
    // Windows remembers the maximized state itself, and our frame would pad a zoomed full screen.
    window->setWindowStates(fullScreen ? Qt::WindowFullScreen : normal);
#else
    // Full screen stays maximized underneath: KWin ignores maximizing a full-screen window, and
    // leaving full screen it restores the size from before, unmaximized if we had dropped that.
    window->setWindowStates(fullScreen ? normal | Qt::WindowFullScreen : normal);
#endif
}

void AppController::takeScreenshot()
{
#ifdef DUCTUS_TEST_HOOKS
    // Tests supply the picture.
    const QString injected = qEnvironmentVariable("DUCTUS_TEST_SCREENSHOT");
    if (!injected.isEmpty()) {
        QTimer::singleShot(200, this, [this, injected] {
            Q_EMIT screenshotTaken(QFileInfo(injected).absoluteFilePath());
        });
        return;
    }
#endif
#if defined(Q_OS_LINUX) && !defined(Q_OS_ANDROID)
    QDBusConnection bus = QDBusConnection::sessionBus();
    if (!bus.isConnected()) {
        Q_EMIT screenshotFailed(tr("Taking screenshots needs a desktop session. Take one with your "
                                   "system's tool and press Ctrl+V."));
        return;
    }
    // Listen on the predictable request path before asking, so a quick answer is not missed.
    const QString token = u"ductus%1"_s.arg(QRandomGenerator::global()->generate());
    const QString sender = bus.baseService().mid(1).replace(u'.', u'_');
    if (!m_screenshotRequest.isEmpty())
        bus.disconnect(QString(), m_screenshotRequest, u"org.freedesktop.portal.Request"_s,
                       u"Response"_s, this,
                       SLOT(onScreenshotResponse(uint, QVariantMap)));
    m_screenshotRequest = u"/org/freedesktop/portal/desktop/request/%1/%2"_s.arg(sender, token);
    bus.connect(u"org.freedesktop.portal.Desktop"_s, m_screenshotRequest,
                u"org.freedesktop.portal.Request"_s, u"Response"_s, this,
                SLOT(onScreenshotResponse(uint, QVariantMap)));
    QDBusMessage call = QDBusMessage::createMethodCall(
        u"org.freedesktop.portal.Desktop"_s, u"/org/freedesktop/portal/desktop"_s,
        u"org.freedesktop.portal.Screenshot"_s, u"Screenshot"_s);
    call << QString() << QVariantMap{{u"interactive"_s, true},
                                     {u"handle_token"_s, token}};
    auto *watcher = new QDBusPendingCallWatcher(bus.asyncCall(call), this);
    connect(watcher, &QDBusPendingCallWatcher::finished, this, [this](QDBusPendingCallWatcher *w) {
        w->deleteLater();
        if (w->isError())
            Q_EMIT screenshotFailed(tr("Your desktop can't take screenshots for Ductus (%1). Take one with "
                                       "your system's tool and press Ctrl+V.")
                                        .arg(w->error().message()));
    });
#elif defined(Q_OS_WIN)
    // The snipping overlay puts its result on the clipboard.
    m_awaitingSnip = true;
    if (!QDesktopServices::openUrl(QUrl(u"ms-screenclip:"_s))) {
        m_awaitingSnip = false;
        Q_EMIT screenshotFailed(tr("The snipping tool didn't start. Press Win+Shift+S, then Ctrl+V."));
    } else {
        QTimer::singleShot(120000, this, [this] {
            if (m_awaitingSnip) {
                m_awaitingSnip = false;
                Q_EMIT screenshotCancelled();
            }
        });
    }
#else
    Q_EMIT screenshotFailed(tr("Take a screenshot with your system's tool, then press Ctrl+V."));
#endif
}

void AppController::onScreenshotResponse(uint response, const QVariantMap &results)
{
    if (response == 0 && results.contains(u"uri"_s))
        Q_EMIT screenshotTaken(results.value(u"uri"_s).toString());
    else if (response == 1)
        Q_EMIT screenshotCancelled();
    else
        Q_EMIT screenshotFailed(tr("The screenshot didn't work."));
}

QByteArray AppController::textForExport(const CanvasEngine &engine)
{
    return layOutText(engine, false);
}

QByteArray AppController::textInPlace(const CanvasEngine &engine)
{
    return layOutText(engine, true);
}

QByteArray AppController::layOutText(const CanvasEngine &engine, bool inPlace)
{
    const rust::Vec<TextPage> pages = library().text_pages(engine, inPlace);
    if (pages.empty())
        return {};
    QHash<std::uint64_t, const TextRow *> texts;
    const rust::Vec<TextRow> rows = engine.texts_of_page();
    for (const TextRow &t : rows)
        texts.insert(t.id, &t);
    QByteArray out;
    QBuffer buffer(&out);
    buffer.open(QIODevice::WriteOnly);
    QPdfWriter writer(&buffer);
    // At 72 dpi a unit is a point.
    writer.setResolution(72);
    writer.setPageMargins(QMarginsF());
    constexpr double pointsPerUnit = 0.75; // Document units are CSS pixels.
    auto pageSize = [](const TextPage &page) {
        return QPageSize(QSizeF(page.width * pointsPerUnit, page.height * pointsPerUnit), QPageSize::Point,
                         QString(), QPageSize::ExactMatch);
    };
    writer.setPageSize(pageSize(pages[0]));
    QPainter painter;
    if (!painter.begin(&writer))
        return {};
    for (std::size_t i = 0; i < pages.size(); ++i) {
        const TextPage &page = pages[i];
        if (i > 0) {
            writer.setPageSize(pageSize(page));
            writer.newPage();
        }
        painter.save();
        painter.scale(pointsPerUnit, pointsPerUnit);
        painter.translate(-page.x, -page.y);
        painter.setClipRect(QRectF(page.x, page.y, page.width, page.height));
        for (std::uint64_t id : page.texts) {
            if (const TextRow *text = texts.value(id))
                paintTextBox(painter, *text);
        }
        painter.restore();
    }
    painter.end();
    return out;
}

#ifndef DUCTUS_NO_PRINTING
bool AppController::paintPages(QPrinter &printer)
{
    std::optional<rust::Box<PrintJob>> job;
    m_active.canvas->finishTextEditing();
    const QByteArray overlay = textForExport(m_active.canvas->engine());
    if (!attempt([&] { job.emplace(library().print_job(m_active.canvas->engine(), bytes(overlay))); }))
        return false;
    const int count = static_cast<int>((*job)->print_page_count());
    const int from = printer.fromPage() > 0 ? printer.fromPage() : 1;
    const int to = printer.toPage() > 0 ? qMin(printer.toPage(), count) : count;
    QPainter painter;
    if (!painter.begin(&printer)) {
        Q_EMIT errorOccurred(tr("Printing could not start."));
        return false;
    }
    // Pages are rendered at up to 200 dpi; the printer scales them up.
    const double factor = qMin(1.0, 200.0 / printer.resolution());
    bool ok = true;
    for (int i = from - 1; ok && i < to; ++i) {
        if (i > from - 1)
            printer.newPage();
        const double aspect = (*job)->print_page_aspect(static_cast<std::size_t>(i));
        QSizeF area(printer.width(), printer.height());
        painter.save();
        // Landscape pages turn sideways on portrait paper (and vice versa).
        if ((aspect > 1) != (area.width() > area.height())) {
            painter.translate(area.width(), 0);
            painter.rotate(90);
            area.transpose();
        }
        QSizeF size(area.width(), area.width() / aspect);
        if (size.height() > area.height())
            size = QSizeF(area.height() * aspect, area.height());
        const QRectF target(QPointF((area.width() - size.width()) / 2, 0), size);
        const int w = qMax(1, qRound(size.width() * factor));
        const int h = qMax(1, qRound(size.height() * factor));
        ok = attempt([&] {
            const rust::Vec<std::uint8_t> pixels =
                (*job)->print_page_pixels(static_cast<std::size_t>(i), w, h);
            const QImage image(pixels.data(), w, h, w * 4, QImage::Format_RGBA8888_Premultiplied);
            painter.drawImage(target, image);
        });
        painter.restore();
    }
    painter.end();
    return ok;
}

void AppController::print()
{
    if (!m_library || !m_active.canvas || currentPage().isEmpty())
        return;
    saveNow();
    QPrinter printer(QPrinter::HighResolution);
    printer.setDocName(currentTitle());
    // Four values per page.
    const int pages = qMax(1, static_cast<int>(library().export_areas(m_active.canvas->engine()).size() / 4));
    QPrintDialog dialog(&printer);
    dialog.setOption(QAbstractPrintDialog::PrintPageRange);
    dialog.setMinMax(1, pages);
    printer.setFromTo(1, pages);
    if (dialog.exec() == QDialog::Accepted && paintPages(printer))
        Q_EMIT notice(tr("Sent to the printer."));
}

bool AppController::printToFile(const QString &fileOrUrl)
{
    if (!m_library || !m_active.canvas || currentPage().isEmpty())
        return false;
    QPrinter printer(QPrinter::HighResolution);
    printer.setOutputFormat(QPrinter::PdfFormat);
    const QString target = PlatformFiles::writable(fileOrUrl);
    printer.setOutputFileName(target);
    return paintPages(printer) && PlatformFiles::deliver(target, fileOrUrl);
}
#else
void AppController::print()
{
    Q_EMIT notice(tr("Printing isn't available here. Share or export the page as a PDF and print it from another app."));
}

bool AppController::printToFile(const QString &)
{
    return false;
}
#endif
