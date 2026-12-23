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
#include <QScopeGuard>
#include <QSettings>
#include <QStandardPaths>
#include <QUrl>

#include <algorithm>

namespace {
QString defaultLibraryPath()
{
    // Tests and portable setups can point the app elsewhere.
    const QString env = qEnvironmentVariable("DUCTUS_LIBRARY");
    if (!env.isEmpty())
        return env;
    const QString saved = QSettings().value(QStringLiteral("library/path")).toString();
    if (!saved.isEmpty())
        return saved;
    // On Android, notes stay inside the app until it may use shared storage.
    return PlatformFiles::hasSharedAccess() ? PlatformFiles::sharedLibraryPath()
                                            : PlatformFiles::privateLibraryPath();
}

}

int NotebookModel::rowCount(const QModelIndex &parent) const
{
    return parent.isValid() ? 0 : static_cast<int>(m_rows.size());
}

QVariant NotebookModel::data(const QModelIndex &index, int role) const
{
    if (!index.isValid() || index.row() >= m_rows.size())
        return {};
    const Row &row = m_rows.at(index.row());
    switch (role) {
    case NameRole:
        return row.name;
    case PathRole:
        return row.path;
    case DepthRole:
        return row.depth;
    case IsFolderRole:
        return row.isFolder;
    case IsPdfRole:
        return row.isPdf;
    case ColorRole:
        return row.color;
    case HasChildrenRole:
        return row.hasChildren;
    case ExpandedRole:
        return row.expanded;
    case ConflictRole:
        return row.conflict;
    case CurrentRole:
        return !row.isFolder && !row.quick && row.path == m_current;
    case IsFileRole:
        return row.isFile;
    case SubtitleRole:
        return row.subtitle;
    case PinnedRole:
        return row.pinned;
    case QuickRole:
        return row.quick;
    case IsNotebookRole:
        return row.isNotebook;
    case SectionRole:
        return row.section;
    case NotebookNameRole:
        return row.notebookName;
    case KindRole:
        return row.kind;
    case PlaceholderRole:
        return row.placeholder;
    default:
        return {};
    }
}

QHash<int, QByteArray> NotebookModel::roleNames() const
{
    return {
        {NameRole, "name"},
        {PathRole, "path"},
        {DepthRole, "depth"},
        {IsFolderRole, "isFolder"},
        {IsPdfRole, "isPdf"},
        {ColorRole, "color"},
        {HasChildrenRole, "hasChildren"},
        {ExpandedRole, "expanded"},
        {ConflictRole, "conflict"},
        {CurrentRole, "isCurrent"},
        {IsFileRole, "isFile"},
        {SubtitleRole, "subtitle"},
        {PinnedRole, "pinned"},
        {QuickRole, "quick"},
        {IsNotebookRole, "isNotebook"},
        {SectionRole, "section"},
        {NotebookNameRole, "notebookName"},
        {KindRole, "kind"},
        {PlaceholderRole, "placeholder"},
    };
}

bool NotebookModel::anyExpanded() const
{
    return std::any_of(m_rows.cbegin(), m_rows.cend(), [](const Row &row) { return !row.quick && row.expanded; });
}

void NotebookModel::setRows(QList<Row> rows)
{
    // Only the rows that differ are removed and inserted, so views keep their scroll position
    // when a folder opens or closes.
    // Another view, with or without section headers: ListView crashes if they change under its rows.
    if ((!rows.isEmpty() && !rows.first().section.isEmpty()) != hasSections()) {
        beginResetModel();
        m_rows = std::move(rows);
        endResetModel();
        Q_EMIT rowsChanged();
        return;
    }
    const auto same = [](const Row &a, const Row &b) { return a.path == b.path && a.section == b.section; };
    const qsizetype shorter = std::min(rows.size(), m_rows.size());
    qsizetype head = 0;
    while (head < shorter && same(rows[head], m_rows[head]))
        ++head;
    qsizetype tail = 0;
    while (tail < shorter - head && same(rows[rows.size() - 1 - tail], m_rows[m_rows.size() - 1 - tail]))
        ++tail;
    if (m_rows.size() - tail > head) {
        beginRemoveRows({}, static_cast<int>(head), static_cast<int>(m_rows.size() - tail - 1));
        m_rows.remove(head, m_rows.size() - tail - head);
        endRemoveRows();
    }
    if (rows.size() - tail > head) {
        beginInsertRows({}, static_cast<int>(head), static_cast<int>(rows.size() - tail - 1));
        m_rows.insert(head, rows.size() - tail - head, Row());
        for (qsizetype i = head; i < rows.size() - tail; ++i)
            m_rows[i] = rows[i];
        endInsertRows();
    }
    m_rows = std::move(rows);
    if (!m_rows.isEmpty())
        Q_EMIT dataChanged(index(0), index(static_cast<int>(m_rows.size()) - 1));
    Q_EMIT rowsChanged();
}

int NotebookModel::treeIndexOf(const QString &path) const
{
    for (qsizetype i = 0; i < m_rows.size(); ++i)
        if (!m_rows[i].quick && m_rows[i].path == path)
            return static_cast<int>(i);
    return -1;
}

void NotebookModel::setCurrent(const QString &path)
{
    if (path == m_current)
        return;
    m_current = path;
    if (!m_rows.isEmpty())
        Q_EMIT dataChanged(index(0), index(static_cast<int>(m_rows.size()) - 1), {CurrentRole});
}

AppController::AppController(QObject *parent)
    : QObject(parent)
{
    const QStringList expanded =
        QSettings().value(QStringLiteral("tree/expanded")).toStringList();
    m_expanded = QSet<QString>(expanded.begin(), expanded.end());
    m_treeFilter = QSettings().value(QStringLiteral("tree/filter"), 3).toInt();
    m_notebookFilter = QSettings().value(QStringLiteral("tree/notebookFilter"), 3).toInt();
    m_notebookView = QSettings().value(QStringLiteral("tree/notebooks"), true).toBool();
    m_folderFocus = QSettings().value(QStringLiteral("tree/focus")).toString();
    m_notebookFocus = QSettings().value(QStringLiteral("tree/notebookFocus")).toString();

    m_saveTimer.setSingleShot(true);
    m_saveTimer.setInterval(QSettings().value(QStringLiteral("saving/delay"), 1500).toInt());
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
    m_recognizer.emplace(open_recognizer());
    qApp->installEventFilter(this);
    m_converter.emplace(open_converter());
    m_convertPoll.setInterval(200);
    connect(&m_convertPoll, &QTimer::timeout, this, &AppController::pollConversion);
    m_importer.emplace(open_importer());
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
        if (m_canvas)
            m_canvas->finishTextEditing();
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
        QTemporaryFile file(QDir::tempPath() + QStringLiteral("/ductus-snip-XXXXXX.png"));
        if (file.open() && image.save(&file, "PNG") && file.flush()) {
            file.close();
            Q_EMIT screenshotTaken(file.fileName());
        } else
            Q_EMIT screenshotFailed(tr("The screenshot could not be read."));
    });
    // Only open folders are watched; catch up on the rest when we come back.
    connect(qApp, &QGuiApplication::applicationStateChanged, this, [this](Qt::ApplicationState state) {
        // Android ends apps in the background without notice: what's typed must be on disk by then.
        if (state != Qt::ApplicationActive) {
#if defined(Q_OS_ANDROID)
            if (m_canvas)
                m_canvas->finishTextEditing();
#endif
            // Elsewhere a box stays open for typing when the user comes back.
            queueSave();
            finishSaves();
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
#if !defined(Q_OS_ANDROID)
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
        if (m_recognizer && (!m_lastInput.isValid() || m_lastInput.elapsed() > 100)) {
            m_lastInput.start();
            (*m_recognizer)->user_active();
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

QString AppController::libraryPath() const
{
    return m_library ? toQ((*m_library)->root()) : QString();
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
    if (n.startsWith(QLatin1Char('.')))
        return tr("A name can't start with a dot.");
    for (const QChar c : n) {
        if (QStringLiteral("/\\:*?\"<>|").contains(c) || c.category() == QChar::Other_Control)
            return tr("A name can't contain “%1”: Windows and sync apps don't allow it in file names.").arg(c);
    }
    if (n.endsWith(QLatin1Char('.')))
        return tr("A name can't end with a dot.");
    return {};
}

void AppController::moveToBack()
{
    PlatformFiles::moveToBack();
}

QString AppController::currentPage() const
{
    return m_library ? toQ((*m_library)->open_page()) : QString();
}

QString AppController::currentTitle() const
{
    return displayName(currentPage());
}

QString AppController::parentOf(const QString &path) const
{
    const qsizetype slash = path.lastIndexOf(QLatin1Char('/'));
    return slash < 0 ? QString() : path.left(slash);
}

bool AppController::inside(const QString &path, const QString &folder)
{
    return folder.isEmpty() || path == folder || path.startsWith(folder + QLatin1Char('/'));
}

void AppController::clearFocusOutside(const QString &path)
{
    const bool folders = !inside(path, m_folderFocus);
    const bool notebooks = !inside(path, m_notebookFocus);
    if (folders) {
        m_folderFocus.clear();
        QSettings().remove(QStringLiteral("tree/focus"));
    }
    if (notebooks) {
        m_notebookFocus.clear();
        QSettings().remove(QStringLiteral("tree/notebookFocus"));
    }
    if (folders || notebooks)
        Q_EMIT treeViewChanged();
}

void AppController::setCanvas(InkCanvas *canvas)
{
    if (canvas == m_canvas || !canvas)
        return;
    if (m_canvas)
        disconnect(m_canvas, nullptr, this, nullptr);
    m_canvas = canvas;
    if (!m_first)
        m_first = canvas;
    hookCanvas(canvas);
    openLibrary(defaultLibraryPath());
    Q_EMIT canvasChanged();
}

void AppController::setOtherCanvas(InkCanvas *canvas)
{
    if (canvas == m_other.canvas || !canvas || canvas == m_canvas)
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
        if (canvas == m_canvas)
            onCanvasEdited();
    });
    // Not from within the canvas's own undo, as this loads another document into it.
    connect(canvas, &InkCanvas::pageStepRequested, this,
            [this, canvas](bool redo) { stepPages(canvas, redo); }, Qt::QueuedConnection);
}

QString AppController::otherPage() const
{
    return m_library ? toQ((*m_library)->parked_page()) : QString();
}

void AppController::activate(InkCanvas *canvas)
{
    if (!canvas || canvas == m_canvas || canvas != m_other.canvas)
        return;
    saveNow();
    finishSaves();
    // Not saved, it stays in its half and is tried again there.
    const bool dirty = m_dirty;
    std::swap(m_canvas, m_other.canvas);
    std::swap(m_openPages, m_other.tabs);
    std::swap(m_previewPage, m_other.preview);
    std::swap(m_views, m_other.views);
    std::swap(m_savedRevision, m_other.savedRevision);
    if (m_library)
        (*m_library)->swap_open();
    setDirty(m_other.dirty);
    m_other.dirty = dirty;
    m_recognitionUnsaved = false;
    storePanes();
    refreshTree();
    Q_EMIT canvasChanged();
    Q_EMIT openPagesChanged();
    Q_EMIT currentPageChanged();
}

void AppController::moveTab(const QString &path, InkCanvas *to)
{
    if (!m_library || !to || (to != m_canvas && to != m_other.canvas))
        return;
    InkCanvas *from = m_openPages.contains(path)    ? m_canvas.data()
                      : m_other.tabs.contains(path) ? m_other.canvas.data()
                                                    : nullptr;
    if (from == to)
        return;
    if (from) {
        // A half's only tab moving into an empty half would show the same thing.
        const QStringList &toTabs = to == m_canvas ? m_openPages : m_other.tabs;
        if ((from == m_canvas ? m_openPages : m_other.tabs).size() == 1 && toTabs.isEmpty())
            return;
        activate(from);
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
    const bool ok = attempt([&] { m_library.emplace(open_library(toStd(path), toStd(dataDir()))); });
    if (!ok)
        return;
    if (!qEnvironmentVariableIsSet("DUCTUS_LIBRARY"))
        QSettings().setValue(QStringLiteral("library/path"), path);
    const QString starter = ensureStarterContent();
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
    if (m_other.canvas && m_canvas != m_first) {
        std::swap(m_canvas, m_other.canvas);
        Q_EMIT canvasChanged();
    }
    m_other.tabs.clear();
    m_other.preview.clear();
    m_other.views.clear();
    if (m_other.canvas) {
        blank(m_other.canvas, m_other.savedRevision);
    }

    // A closed page stays closed; a new library starts on its starter page.
    const auto exists = [this](const QString &page) {
        return QFileInfo::exists(toQ((*m_library)->page_file(toStd(page))));
    };
    const auto stored = [&](const QVariantMap &pane, QString *page) {
        QStringList tabs;
        for (const QString &tab : pane.value(QStringLiteral("tabs")).toStringList())
            if (exists(tab))
                tabs << tab;
        *page = pane.value(QStringLiteral("page")).toString();
        if (!tabs.contains(*page))
            *page = tabs.value(0);
        return tabs;
    };
    const QVariantMap record =
        QSettings().value(QStringLiteral("library/panes")).toMap().value(libraryPath()).toMap();
    QString last;
    QStringList tabs = stored(record.value(QStringLiteral("first")).toMap(), &last);
    if (!starter.isEmpty()) {
        last = starter;
        tabs = {starter};
    }
    m_views.clear();
    m_previewPage.clear();
    setOpenPages(tabs);
    if (!last.isEmpty()) {
        openInNewTab(last);
    } else {
        if (m_canvas) {
            blank(m_canvas, m_savedRevision);
        }
        setDirty(false);
        Q_EMIT openPagesChanged();
        Q_EMIT currentPageChanged();
    }
    // The other half of a split comes back too.
    QString beside;
    const QStringList besideTabs = stored(record.value(QStringLiteral("second")).toMap(), &beside);
    if (!last.isEmpty() && starter.isEmpty() && m_other.canvas && !beside.isEmpty()
        && !tabs.contains(beside)) {
        activate(m_other.canvas);
        QStringList own;
        for (const QString &tab : besideTabs)
            if (!m_other.tabs.contains(tab))
                own << tab;
        setOpenPages(own);
        openInNewTab(beside);
        if (record.value(QStringLiteral("active")).toInt() == 0)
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
    QSettings().setValue(QStringLiteral("display/software"), on);
    Q_EMIT softwareRenderingChanged();
}

bool AppController::notesInsideApp() const
{
    return PlatformFiles::insideApp(libraryPath());
}

bool AppController::storageQuestionPending() const
{
    return notesInsideApp() && !qEnvironmentVariableIsSet("DUCTUS_LIBRARY")
           && !QSettings().value(QStringLiteral("library/storageAsked"), false).toBool();
}

void AppController::storageQuestionAnswered()
{
    QSettings().setValue(QStringLiteral("library/storageAsked"), true);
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
    if (m_canvas)
        m_canvas->finishTextEditing();
    if (!prepareClose())
        return;
    const QString page = currentPage();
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
    QString page;
    attempt([&] {
        if (!(*m_library)->is_empty() || !m_canvas)
            return;
        const rust::String subject = (*m_library)->create_folder("", toStd(tr("My Notebook")));
        (*m_library)->set_color(toStd(toQ(subject)), "#5a43c0");
        (*m_library)->set_notebook(toStd(toQ(subject)), subject);
        page = toQ((*m_library)->create_page(toStd(toQ(subject)), toStd(tr("First page")),
                                             m_canvas->engine()));
        m_expanded.insert(toQ(subject));
        storeExpanded();
    });
    return page;
}

void AppController::storePanes()
{
    if (!m_library)
        return;
    const QVariantMap active{{QStringLiteral("tabs"), m_openPages}, {QStringLiteral("page"), currentPage()}};
    const QVariantMap other{{QStringLiteral("tabs"), m_other.tabs}, {QStringLiteral("page"), otherPage()}};
    const bool firstActive = m_canvas == m_first;
    QSettings settings;
    QVariantMap panes = settings.value(QStringLiteral("library/panes")).toMap();
    if (m_openPages.isEmpty() && m_other.tabs.isEmpty())
        panes.remove(libraryPath());
    else
        panes.insert(libraryPath(), QVariantMap{{QStringLiteral("first"), firstActive ? active : other},
                                                {QStringLiteral("second"), firstActive ? other : active},
                                                {QStringLiteral("active"), firstActive ? 0 : 1}});
    settings.setValue(QStringLiteral("library/panes"), panes);
}

void AppController::closePage()
{
    const QString page = currentPage();
    if (!m_library || !m_canvas || page.isEmpty())
        return;
    const qsizetype at = m_openPages.indexOf(page);
    QStringList rest = m_openPages;
    rest.removeAll(page);
    if (!rest.isEmpty()) {
        showPage(rest.at(qBound(qsizetype(0), at, rest.size() - 1)), false);
        if (currentPage() != page)
            closeTab(page);
        return;
    }
    m_canvas->finishTextEditing();
    if (!flushPage())
        return;
    (*m_library)->close_page();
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
        attempt([&] { (*m_library)->add_recent(toStd(page)); });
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
    if (path == m_previewPage)
        m_previewPage.clear();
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
    m_views.remove(path);
    QStringList tabs = m_openPages;
    tabs.removeAll(path);
    setOpenPages(tabs);
}

void AppController::switchTab(int delta)
{
    const qsizetype count = m_openPages.size();
    if (count < 2)
        return;
    const qsizetype at = m_openPages.indexOf(currentPage());
    showPage(m_openPages.at(((at + delta) % count + count) % count), false);
}

void AppController::setOpenPages(const QStringList &pages)
{
    const bool changed = pages != m_openPages;
    m_openPages = pages;
    if (!pages.contains(m_previewPage))
        m_previewPage.clear();
    storePanes();
    if (changed)
        Q_EMIT openPagesChanged();
}

QString AppController::moved(const QString &path, const QString &from, const QString &to)
{
    if (path == from)
        return to;
    if (path.startsWith(from + QLatin1Char('/')))
        return to + path.mid(from.size());
    return path;
}

void AppController::followMove(const QString &from, const QString &to)
{
    QStringList tabs;
    for (const QString &page : std::as_const(m_openPages))
        tabs << moved(page, from, to);
    m_previewPage = moved(m_previewPage, from, to);
    QHash<QString, View> views;
    for (auto it = m_views.cbegin(); it != m_views.cend(); ++it)
        views.insert(moved(it.key(), from, to), it.value());
    m_views = views;
    for (QString &page : m_other.tabs)
        page = moved(page, from, to);
    m_other.preview = moved(m_other.preview, from, to);
    QHash<QString, View> otherViews;
    for (auto it = m_other.views.cbegin(); it != m_other.views.cend(); ++it)
        otherViews.insert(moved(it.key(), from, to), it.value());
    m_other.views = otherViews;
    setOpenPages(tabs);
    Q_EMIT openPagesChanged();
}

void AppController::insertBlankPage()
{
    if (!m_canvas)
        return;
    QVariantList pages;
    const int current = qMax(0, m_canvas->currentSheet());
    for (int i = 0; i < m_canvas->sheetCount(); ++i) {
        pages.append(QVariantMap{{QStringLiteral("from"), i}});
        if (i == current)
            pages.append(QVariantMap{{QStringLiteral("from"), i}, {QStringLiteral("blank"), true}});
    }
    if (arrangePages(pages))
        Q_EMIT notice(tr("Blank page added."));
}

bool AppController::arrangePages(const QVariantList &pages)
{
    rust::Vec<SheetMove> sheets;
    for (const QVariant &page : pages) {
        const QVariantMap p = page.toMap();
        sheets.push_back({static_cast<std::uint32_t>(p.value(QStringLiteral("from")).toInt()),
                          static_cast<std::uint8_t>(p.value(QStringLiteral("turns")).toInt() & 3),
                          p.value(QStringLiteral("blank")).toBool()});
    }
    return changePages([&] { (*m_library)->arrange_sheets(m_canvas->engine(), std::move(sheets)); });
}

void AppController::stepPages(InkCanvas *canvas, bool redo)
{
    activate(canvas);
    if (canvas == m_canvas)
        changePages([&] { (*m_library)->undo_sheets(redo); });
}

/// Around a change to the open page's file: saved before, loaded again after.
bool AppController::changePages(const std::function<void()> &change)
{
    const QString page = currentPage();
    if (!m_library || !m_canvas || page.isEmpty())
        return false;
    m_canvas->finishTextEditing();
    if (!flushPage() || !attempt(change))
        return false;
    openPage(page);
    // Text boxes of a PDF are laid out by the canvas, for other readers.
    if (page.endsWith(QLatin1String(".pdf"), Qt::CaseInsensitive) && !textOverlay().isEmpty()) {
        setDirty(true);
        queueSave();
    }
    refreshIndex();
    updatePageSteps();
    return true;
}

void AppController::updatePageSteps()
{
    if (m_canvas && m_library)
        m_canvas->setPageSteps((*m_library)->can_undo_sheets(), (*m_library)->can_redo_sheets());
}

void AppController::refreshTree()
{
    if (!m_library)
        return;
    // The focus is gone, no notebook any more, or belongs to another library.
    const auto gone = [this](const QString &folder) {
        return !folder.isEmpty() && !QFileInfo(libraryPath() + QLatin1Char('/') + folder).isDir();
    };
    if (gone(m_folderFocus)) {
        m_folderFocus.clear();
        QSettings().remove(QStringLiteral("tree/focus"));
        Q_EMIT treeViewChanged();
    }
    if (gone(m_notebookFocus) || (!m_notebookFocus.isEmpty() && notebookName(m_notebookFocus).isEmpty())) {
        m_notebookFocus.clear();
        QSettings().remove(QStringLiteral("tree/notebookFocus"));
        Q_EMIT treeViewChanged();
    }
    QStringList expanded(m_expanded.begin(), m_expanded.end());
    attempt([&] {
        const rust::Vec<TreeRow> rows =
            (*m_library)->rows(toStd(expanded.join(QLatin1Char('\n'))),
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
    rewatch();
}

void AppController::rewatch()
{
    if (!m_library)
        return;
    // Only the root and open folders: collapsed ones are checked when the app is activated.
    const QString root = libraryPath();
    QSet<QString> wanted{root};
    for (const QString &folder : std::as_const(m_expanded)) {
        const QString dir = root + QLatin1Char('/') + folder;
        if (QFileInfo(dir).isDir())
            wanted.insert(dir);
    }
    for (const QString &page : {currentPage(), otherPage()})
        if (!page.isEmpty())
            wanted.insert(toQ((*m_library)->page_file(toStd(page))));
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

void AppController::openPage(const QString &path)
{
    showPage(path, false);
}

void AppController::showPage(const QString &path, bool newTab)
{
    if (!m_library || !m_canvas)
        return;
    // A page shows in one half only: its own.
    if (m_other.tabs.contains(path))
        activate(m_other.canvas);
    m_canvas->finishTextEditing();
    if (!flushPage())
        return;
    const QString before = currentPage();
    CanvasEngine &engine = m_canvas->engine();
    if (m_openPages.contains(before))
        m_views.insert(before, {engine.zoom(), engine.offset_x(), engine.offset_y()});
    const bool ok = attempt([&] { (*m_library)->load_into(toStd(path), engine); });
    if (!ok)
        return;
    // A tab comes back scrolled where it was left.
    if (const auto view = m_views.constFind(path); view != m_views.cend())
        engine.set_view(view->zoom, view->x, view->y);
    m_canvas->documentReplaced();
    m_savedRevision = m_canvas->revision();
    setDirty(false);
    storePanes();
    if (!m_openPages.contains(path)) {
        QStringList tabs = m_openPages;
        const qsizetype preview = tabs.indexOf(m_previewPage);
        if (!newTab && preview >= 0) {
            m_views.remove(m_previewPage);
            tabs[preview] = path;
        } else {
            const qsizetype at = tabs.indexOf(before);
            tabs.insert(at < 0 ? tabs.size() : at + 1, path);
        }
        if (!newTab)
            m_previewPage = path;
        setOpenPages(tabs);
    } else if (newTab) {
        keepTab(path);
    }
    if (m_holdRecent)
        m_heldRecent << path;
    else
        attempt([&] { (*m_library)->add_recent(toStd(path)); });
    expandTo(path);
    // The open page is always in the sidebar.
    clearFocusOutside(path);
    refreshTree();
    Q_EMIT currentPageChanged();
}

void AppController::expandTo(const QString &path)
{
    QString folder = parentOf(path);
    bool changed = false;
    while (!folder.isEmpty()) {
        if (!m_expanded.contains(folder)) {
            m_expanded.insert(folder);
            changed = true;
        }
        folder = parentOf(folder);
    }
    if (changed)
        storeExpanded();
}

void AppController::storeExpanded()
{
    QStringList list(m_expanded.begin(), m_expanded.end());
    list.sort();
    QSettings().setValue(QStringLiteral("tree/expanded"), list);
}

void AppController::toggleExpanded(const QString &path)
{
    if (!m_expanded.remove(path))
        m_expanded.insert(path);
    storeExpanded();
    refreshTree();
}

QString AppController::newFolder(const QString &parent, bool section)
{
    if (!m_library)
        return {};
    QString path;
    attempt([&] {
        const QString base = section ? tr("New section") : tr("New folder");
        const rust::String name = (*m_library)->unique_name(toStd(parent), toStd(base));
        path = toQ((*m_library)->create_folder(toStd(parent), name));
    });
    if (path.isEmpty())
        return {};
    // Like a new notebook, so it is never an empty, hidden folder.
    if (section && !createPage(path).isEmpty()) {
        m_expanded.insert(path);
        storeExpanded();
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
            const rust::String unique = (*m_library)->unique_name(toStd(location), toStd(name.trimmed()));
            folder = toQ((*m_library)->create_folder(toStd(location), unique));
        }
        (*m_library)->set_notebook(toStd(folder), toStd(name));
    });
    if (!ok || folder.isEmpty())
        return {};
    if (ownFolder)
        page = createPage(folder);
    m_expanded.insert(folder);
    storeExpanded();
    if (!page.isEmpty())
        openInNewTab(page);
    else
        refreshTree();
    Q_EMIT revealRequested(folder);
    return folder;
}

QVariantMap AppController::newPagePaper() const
{
    QString kind = QStringLiteral("endless");
    QString pattern = QStringLiteral("dotted");
    bool landscape = false;
    const QSettings settings;
    if (settings.value(QStringLiteral("pages/useDefault"), false).toBool()) {
        kind = settings.value(QStringLiteral("pages/kind"), kind).toString();
        landscape = settings.value(QStringLiteral("pages/landscape"), false).toBool();
        pattern = settings.value(QStringLiteral("pages/pattern"), pattern).toString();
    } else if (m_canvas && m_canvas->pageKind() != QLatin1String("pdf")) {
        kind = m_canvas->pageKind();
        landscape = m_canvas->pageLandscape();
        pattern = m_canvas->pagePattern();
    }
    return {{QStringLiteral("kind"), kind}, {QStringLiteral("landscape"), landscape}, {QStringLiteral("pattern"), pattern}};
}

QString AppController::addPage(const QString &folder, const QString &name, const QVariantMap &paper)
{
    if (!m_library || !m_canvas || !ensureFolder(folder))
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
    if (folder != inboxFolder() || QFileInfo(libraryPath() + QLatin1Char('/') + folder).isDir())
        return true;
    return attempt([&] {
        (*m_library)->create_folder("", toStd(folder));
        (*m_library)->set_notebook(toStd(folder), toStd(folder));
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
    const QStringList names = folder.split(QLatin1Char('/'), Qt::SkipEmptyParts);
    for (qsizetype i = 0; i < names.size(); ++i) {
        const QString notebook = notebookName(names.mid(0, i + 1).join(QLatin1Char('/')));
        parts << (notebook.isEmpty() ? names[i] : notebook);
    }
    return parts.join(QStringLiteral(" \u203a "));
}

QVariantList AppController::notebookList() const
{
    QVariantList out;
    if (!m_library)
        return out;
    const QStringList lines = toQ((*m_library)->notebook_list()).split(QLatin1Char('\n'), Qt::SkipEmptyParts);
    for (const QString &line : lines)
        out.append(QVariantMap{{QStringLiteral("path"), line.section(QLatin1Char('\t'), 0, 0)},
                               {QStringLiteral("name"), line.section(QLatin1Char('\t'), 1)}});
    return out;
}

QString AppController::uniqueName(const QString &folder, const QString &name) const
{
    return m_library ? toQ((*m_library)->unique_name(toStd(folder), toStd(name.trimmed()))) : name;
}

QVariantList AppController::pageTargets() const
{
    QVariantList out;
    if (!m_library)
        return out;
    const QString inbox = inboxFolder();
    bool hasInbox = false;
    const QStringList lines = toQ((*m_library)->page_targets()).split(QLatin1Char('\n'), Qt::SkipEmptyParts);
    for (const QString &line : lines) {
        const QString path = line.section(QLatin1Char('\t'), 0, 0);
        hasInbox = hasInbox || path == inbox;
        out.append(QVariantMap{{QStringLiteral("path"), path},
                               {QStringLiteral("label"), line.section(QLatin1Char('\t'), 1)}});
    }
    if (!hasInbox)
        out.prepend(QVariantMap{{QStringLiteral("path"), inbox}, {QStringLiteral("label"), inbox}});
    return out;
}

QVariantList AppController::subfolders(const QString &folder) const
{
    QVariantList out;
    if (!m_library)
        return out;
    const QStringList lines = toQ((*m_library)->subfolders(toStd(folder))).split(QLatin1Char('\n'), Qt::SkipEmptyParts);
    for (const QString &line : lines) {
        const QString name = line.section(QLatin1Char('\t'), 0, 0);
        out.append(QVariantMap{{QStringLiteral("name"), name},
                               {QStringLiteral("path"), folder.isEmpty() ? name : folder + QLatin1Char('/') + name},
                               {QStringLiteral("notebook"), line.section(QLatin1Char('\t'), 1)}});
    }
    return out;
}

void AppController::setNotebook(const QString &folder, const QString &name)
{
    if (m_library && attempt([&] { (*m_library)->set_notebook(toStd(folder), toStd(name)); }))
        refreshTree();
}

QString AppController::notebookName(const QString &folder) const
{
    return m_library ? toQ((*m_library)->notebook_name(toStd(folder))) : QString();
}

QString AppController::notebookOf(const QString &path) const
{
    return m_library ? toQ((*m_library)->notebook_of(toStd(path))) : QString();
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
        QDesktopServices::openUrl(QUrl::fromLocalFile(toQ((*m_library)->data_dir())));
}

QString AppController::displayName(const QString &path) const
{
    const QString name = (path.isEmpty() ? libraryPath() : path).section(QLatin1Char('/'), -1);
    // PDFs show without their extension, as in the sidebar.
    if (!path.isEmpty() && name.endsWith(QStringLiteral(".pdf"), Qt::CaseInsensitive))
        return name.chopped(4);
    return name;
}

void AppController::showInNotebooks(const QString &path)
{
    setNotebookView(true);
    if (!inside(path, m_notebookFocus))
        setTreeFocus(QString());
    m_expanded.insert(path);
    storeExpanded();
    refreshTree();
    Q_EMIT revealRequested(path);
}

QString AppController::createPage(const QString &parent, const QString &baseName, const QVariantMap &paper)
{
    if (!m_library || !m_canvas)
        return {};
    QString path;
    attempt([&] {
        const QString base = baseName.trimmed().isEmpty() ? tr("Untitled page") : baseName.trimmed();
        const rust::String name = (*m_library)->unique_name(toStd(parent), toStd(base));
        const QVariantMap style = paper.isEmpty() ? newPagePaper() : paper;
        path = toQ((*m_library)->create_page_styled(
            toStd(parent), name, m_canvas->engine(), toStd(style.value(QStringLiteral("kind")).toString()),
            style.value(QStringLiteral("landscape")).toBool(),
            toStd(style.value(QStringLiteral("pattern")).toString())));
    });
    return path;
}

QString AppController::rename(const QString &path, const QString &name)
{
    if (!m_library)
        return {};
    if (!prepareClose())
        return {};
    const rust::Vec<rust::String> linked = linkedPages(path);
    QString renamed;
    attempt([&] { renamed = toQ((*m_library)->rename(toStd(path), toStd(name))); });
    if (renamed.isEmpty())
        return {};
    if (m_keepVisible == path)
        m_keepVisible = renamed;
    // Keep expansion state for a renamed folder and everything inside it.
    QSet<QString> updated;
    for (const QString &e : std::as_const(m_expanded))
        updated.insert(moved(e, path, renamed));
    m_expanded = updated;
    storeExpanded();
    followMove(path, renamed);
    relinkPages(linked, path, renamed);
    if (!currentPage().isEmpty())
        storePanes();
    refreshTree();
    refreshIndex();
    Q_EMIT currentPageChanged();
    return renamed;
}

QString AppController::moveTo(const QString &path, const QString &parent)
{
    if (!m_library || parentOf(path) == parent)
        return {};
    if (!prepareClose())
        return {};
    const rust::Vec<rust::String> linked = linkedPages(path);
    QString moved;
    if (!attempt([&] { moved = toQ((*m_library)->move_to(toStd(path), toStd(parent), -1)); }))
        return {};
    // Expansion follows the move; the new place opens.
    QSet<QString> updated;
    for (const QString &e : std::as_const(m_expanded))
        updated.insert(AppController::moved(e, path, moved));
    for (QString folder = parent; !folder.isEmpty(); folder = parentOf(folder))
        updated.insert(folder);
    m_expanded = updated;
    storeExpanded();
    followMove(path, moved);
    relinkPages(linked, path, moved);
    m_keepVisible = moved;
    if (!currentPage().isEmpty())
        storePanes();
    refreshTree();
    refreshIndex();
    Q_EMIT currentPageChanged();
    const QString notebook = notebookName(notebookOf(moved));
    Q_EMIT notice(tr("Moved to %1.").arg(notebook.isEmpty() ? displayName(parent) : notebook));
    return moved;
}

void AppController::remove(const QString &path)
{
    if (!m_library)
        return;
    const QString open = currentPage();
    const bool openInside = inside(open, path) && !open.isEmpty();
    const QString besideOpen = otherPage();
    const bool besideInside = !besideOpen.isEmpty() && inside(besideOpen, path);
    if ((openInside || besideInside) && !prepareClose())
        return;
    // Where to go instead: the next tab, else the next page beside it, else the one before.
    QStringList tabs;
    for (const QString &page : std::as_const(m_openPages))
        if (!inside(page, path))
            tabs << page;
    QString neighbour;
    if (openInside && !tabs.isEmpty()) {
        const qsizetype at = m_openPages.indexOf(open);
        for (qsizetype i = 1; i < m_openPages.size() && neighbour.isEmpty(); ++i)
            if (tabs.contains(m_openPages.value(at + i)))
                neighbour = m_openPages.at(at + i);
        if (neighbour.isEmpty())
            neighbour = tabs.last();
    } else if (openInside) {
        const QString parent = parentOf(path);
        QStringList pages;
        for (const NotebookModel::Row &row : m_tree.rows()) {
            if (!row.quick && row.placeholder.isEmpty() && !row.isFolder && !row.isFile
                && (row.path == path || parentOf(row.path) == parent) && !pages.contains(row.path))
                pages << row.path;
        }
        const qsizetype at = pages.indexOf(path);
        if (at >= 0 && at + 1 < pages.size())
            neighbour = pages.at(at + 1);
        else if (at > 0)
            neighbour = pages.at(at - 1);
    }
    QString name;
    for (const NotebookModel::Row &row : m_tree.rows())
        if (row.path == path)
            name = row.isNotebook && !row.notebookName.isEmpty() ? row.notebookName : row.name;
    if (name.isEmpty())
        name = path.section(QLatin1Char('/'), -1);
    QString id;
    if (!attempt([&] { id = toQ((*m_library)->remove(toStd(path))); }))
        return;
    for (const QString &page : std::as_const(m_openPages))
        if (!tabs.contains(page))
            m_views.remove(page);
    setOpenPages(tabs);
    // The other half of a split loses it too, and shows another of its tabs.
    QStringList besideTabs;
    for (const QString &page : std::as_const(m_other.tabs)) {
        if (inside(page, path))
            m_other.views.remove(page);
        else
            besideTabs << page;
    }
    m_other.tabs = besideTabs;
    if (!besideTabs.contains(m_other.preview))
        m_other.preview.clear();
    if (besideInside && m_other.canvas) {
        if (besideTabs.isEmpty()) {
            blank(m_other.canvas, m_other.savedRevision);
        } else {
            InkCanvas *back = m_canvas;
            activate(m_other.canvas);
            openPage(besideTabs.first());
            activate(back);
        }
    }
    storePanes();
    Q_EMIT openPagesChanged();
    refreshTree();
    refreshIndex();
    if (openInside) {
        if (!neighbour.isEmpty()) {
            openPage(neighbour);
        } else {
            unloadPage();
        }
    }
    Q_EMIT trashed(name, id);
}

QString AppController::readableOrError(const QString &fileOrUrl)
{
    const QString file = PlatformFiles::readable(fileOrUrl);
    if (file.isEmpty())
        Q_EMIT errorOccurred(tr("%1 can't be read.").arg(PlatformFiles::displayName(fileOrUrl)));
    return file;
}

void AppController::blank(InkCanvas *canvas, quint64 &savedRevision)
{
    canvas->engine().unload();
    canvas->documentReplaced();
    savedRevision = canvas->revision();
}

void AppController::unloadPage()
{
    setOpenPages({});
    m_views.clear();
    blank(m_canvas, m_savedRevision);
    setDirty(false);
    storePanes();
    refreshTree();
    rewatch();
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
    rust::Vec<TrashRow> rows;
    if (!attempt([&] { rows = (*m_library)->trash_rows(); }))
        return out;
    for (const TrashRow &row : rows) {
        out << QVariantMap{
            {QStringLiteral("id"), toQ(row.id)},
            {QStringLiteral("name"), toQ(row.name)},
            {QStringLiteral("location"), toQ(row.location)},
            {QStringLiteral("kind"), toQ(row.kind)},
            {QStringLiteral("deleted"), QDateTime::fromMSecsSinceEpoch(qint64(row.deleted))},
        };
    }
    return out;
}

QString AppController::restoreFromTrash(const QString &id)
{
    if (!m_library)
        return {};
    QString rel;
    if (!attempt([&] { rel = toQ((*m_library)->restore(toStd(id))); }))
        return {};
    m_keepVisible = rel;
    refreshTree();
    refreshIndex();
    // A page opens; a folder is revealed.
    if (QFileInfo(libraryPath() + QLatin1Char('/') + rel).isDir())
        reveal(rel);
    else
        openInNewTab(rel);
    Q_EMIT notice(tr("“%1” is back.").arg(rel.section(QLatin1Char('/'), -1)));
    return rel;
}

void AppController::purgeFromTrash(const QString &id)
{
    if (m_library)
        attempt([&] { (*m_library)->purge(toStd(id)); });
}

void AppController::emptyTrash()
{
    if (m_library && attempt([&] { (*m_library)->empty_trash(); }))
        Q_EMIT notice(tr("The trash is empty."));
}

QVariantList AppController::pageVersions(const QString &path)
{
    QVariantList out;
    if (!m_library || path.isEmpty())
        return out;
    rust::Vec<std::uint64_t> saved;
    if (!attempt([&] { saved = (*m_library)->versions(toStd(path)); }))
        return out;
    for (const std::uint64_t ms : saved) {
        out << QVariantMap{
            {QStringLiteral("saved"), double(ms)},
            {QStringLiteral("date"), QDateTime::fromMSecsSinceEpoch(qint64(ms))},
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
    if (!attempt([&] { (*m_library)->restore_version(toStd(path), std::uint64_t(saved)); }))
        return false;
    if (isOpen)
        openPage(path);
    refreshIndex();
    Q_EMIT notice(tr("The earlier version is back. The one it replaced is kept as a version too."));
    return true;
}

QString AppController::copyVersion(const QString &path, double saved)
{
    if (!m_library)
        return {};
    const QDateTime when = QDateTime::fromMSecsSinceEpoch(qint64(saved));
    QString stem = path.section(QLatin1Char('/'), -1);
    if (stem.endsWith(QStringLiteral(".pdf"), Qt::CaseInsensitive))
        stem.chop(4);
    const QString name = tr("%1 (%2)").arg(stem, when.toString(QStringLiteral("yyyy-MM-dd HH.mm")));
    QString rel;
    if (!attempt([&] { rel = toQ((*m_library)->copy_version(toStd(path), std::uint64_t(saved), toStd(name))); }))
        return {};
    m_keepVisible = rel;
    refreshTree();
    refreshIndex();
    openInNewTab(rel);
    return rel;
}

void AppController::setColor(const QString &path, const QString &color)
{
    if (m_library && attempt([&] { (*m_library)->set_color(toStd(path), toStd(color)); }))
        refreshTree();
}

QStringList AppController::moveSiblings(const QString &path, bool *notebookList) const
{
    const auto notebook = std::find_if(m_tree.rows().cbegin(), m_tree.rows().cend(), [&](const auto &row) {
        return !row.quick && row.path == path && row.isNotebook && row.depth == 0;
    });
    *notebookList = m_notebookView && notebook != m_tree.rows().cend();
    QStringList siblings;
    if (*notebookList) {
        for (const NotebookModel::Row &row : m_tree.rows())
            if (!row.quick && row.isNotebook && row.depth == 0 && !siblings.contains(row.path))
                siblings << row.path;
        return siblings;
    }
    const QString parent = parentOf(path);
    for (const NotebookModel::Row &row : m_tree.rows())
        if (!row.quick && row.placeholder.isEmpty() && parentOf(row.path) == parent && !siblings.contains(row.path))
            siblings << row.path;
    return siblings;
}

int AppController::moveOptions(const QString &path) const
{
    bool notebookList = false;
    const QStringList siblings = moveSiblings(path, &notebookList);
    const qsizetype index = siblings.indexOf(path);
    if (index < 0)
        return 0;
    return (index > 0 ? 1 : 0) | (index + 1 < siblings.size() ? 2 : 0);
}

void AppController::moveBeside(const QString &path, const QString &target)
{
    bool notebookList = false;
    const QStringList siblings = moveSiblings(path, &notebookList);
    const qsizetype from = siblings.indexOf(path);
    const qsizetype to = siblings.indexOf(target);
    if (from >= 0 && to >= 0 && from != to)
        moveBy(path, int(to - from));
}

void AppController::moveBy(const QString &path, int delta)
{
    if (!m_library)
        return;
    bool notebookList = false;
    const QStringList siblings = moveSiblings(path, &notebookList);
    if (notebookList) {
        if (attempt([&] {
                (*m_library)->move_notebook(toStd(path), delta, toStd(treeFocus()));
            }))
            refreshTree();
        return;
    }
    const qsizetype index = siblings.indexOf(path);
    const qsizetype target = index + delta;
    if (index < 0 || target < 0 || target >= siblings.size())
        return;
    const QString parent = parentOf(path);
    if (attempt([&] { (*m_library)->move_to(toStd(path), toStd(parent), int(target)); }))
        refreshTree();
}

void AppController::onCanvasEdited()
{
    if (!m_canvas || m_canvas->revision() == m_savedRevision)
        return;
    setDirty(true);
    if (m_library && (*m_library)->can_redo_sheets()) {
        (*m_library)->drop_sheet_redo();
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
    if (dirty == m_dirty)
        return;
    m_dirty = dirty;
    Q_EMIT unsavedChanged();
}

void AppController::setAutosaveDelay(int ms)
{
    if (ms == autosaveDelay())
        return;
    m_saveTimer.setInterval(ms);
    QSettings().setValue(QStringLiteral("saving/delay"), ms);
    if (ms > 0 && m_dirty)
        m_saveTimer.start();
    Q_EMIT autosaveDelayChanged();
}

void AppController::save()
{
    if (m_canvas)
        m_canvas->commitTextDraft();
    queueSave();
}

void AppController::saveNow()
{
    if (m_canvas)
        m_canvas->finishTextEditing();
    queueSave();
}

bool AppController::flushPage()
{
    saveNow();
    finishSaves();
    if (m_dirty)
        Q_EMIT saveBlocked(currentTitle(), m_saveError);
    return !m_dirty;
}

void AppController::discardChanges()
{
    if (!m_library || !m_canvas)
        return;
    m_recognitionUnsaved = false;
    setDirty(false);
    const QString page = currentPage();
    CanvasEngine &engine = m_canvas->engine();
    const View view{engine.zoom(), engine.offset_x(), engine.offset_y()};
    if (!QFileInfo::exists(toQ((*m_library)->page_file(toStd(page))))
        || !attempt([&] { (*m_library)->load_into(toStd(page), engine); })) {
        (*m_library)->close_page();
        unloadPage();
        return;
    }
    engine.set_view(view.zoom, view.x, view.y);
    m_canvas->documentReplaced();
    m_savedRevision = m_canvas->revision();
}

bool AppController::prepareClose()
{
    if (!flushPage())
        return false;
    if (m_other.dirty) {
        InkCanvas *back = m_canvas;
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
    if ((!m_dirty && !m_recognitionUnsaved) || !m_library || !m_canvas)
        return;
    // A PDF written on directly shows its text boxes in every reader, laid out as here.
    const QByteArray texts = currentPage().endsWith(QLatin1String(".pdf"), Qt::CaseInsensitive)
        ? textOverlay()
        : QByteArray();
    if (attempt([&] { (*m_library)->save_from(m_canvas->engine(), bytes(texts), m_dirty); })) {
        m_savedRevision = m_canvas->revision();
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
    const bool busy = (*m_library)->saving();
    const rust::Vec<SavedPage> saved = (*m_library)->take_saved();
    for (const SavedPage &s : saved) {
        const QString page = toQ(s.path);
        if (!s.error.empty()) {
            // Handwriting read for search is read again when needed.
            if (!s.edited)
                continue;
            m_saveError = toQ(s.error);
            Q_EMIT errorOccurred(tr("Could not save %1: %2").arg(displayName(page), m_saveError));
            if (page == currentPage())
                setDirty(true);
            else if (page == otherPage())
                m_other.dirty = true;
            m_retryTimer.start();
            continue;
        }
        // An earlier save of the same page may have failed; this one holds everything.
        if (s.edited && page == currentPage() && m_canvas && m_canvas->revision() == m_savedRevision)
            setDirty(false);
        else if (s.edited && page == otherPage())
            m_other.dirty = false;
        if ((*m_library)->take_conflict())
            Q_EMIT notice(tr("Another device changed this page. Its version was kept as a conflict copy."));
        if (m_search) {
            (*m_search)->reindex(s.path);
            m_indexTimer.start();
        }
        // Lines still queued are not prepared again; the rest follow once they are read.
        if (page == currentPage() && recognizerKind() != u"off" && (*m_recognizer)->pending() == 0)
            m_recognizeTimer.start();
    }
    // An atomic save replaces the file, which ends the watch on it.
    if (!saved.empty())
        QTimer::singleShot(0, this, &AppController::rewatch);
    if (!busy)
        m_savePoll.stop();
}

void AppController::finishSaves()
{
    if (!m_library)
        return;
    (*m_library)->wait_saved();
    pollSaves();
}

void AppController::onFileChanged(const QString &file)
{
    if (!m_library || !m_canvas)
        return;
    const bool parked = !otherPage().isEmpty() && file == toQ((*m_library)->page_file(toStd(otherPage())));
    const QString page = parked ? otherPage() : currentPage();
    InkCanvas *canvas = parked ? m_other.canvas : m_canvas;
    if (!canvas || page.isEmpty() || file != toQ((*m_library)->page_file(toStd(page))))
        return;
    finishSaves();
    QTimer::singleShot(0, this, &AppController::rewatch);
    if (!(*m_library)->changed_on_disk(toStd(page)))
        return;
    if (canvas->engine().is_drawing()) {
        QTimer::singleShot(150, this, [this, file] { onFileChanged(file); });
        return;
    }
    if (!parked)
        canvas->finishTextEditing();
    if (parked ? m_other.dirty : m_dirty) {
        // The writer preserves the incoming file before replacing it.
        if (!parked)
            queueSave();
        return;
    }
    CanvasEngine &engine = canvas->engine();
    const View view{engine.zoom(), engine.offset_x(), engine.offset_y()};
    if (parked)
        (*m_library)->swap_open();
    const bool ok = attempt([&] { (*m_library)->load_into(toStd(page), engine); });
    if (parked)
        (*m_library)->swap_open();
    if (ok) {
        engine.set_view(view.zoom, view.x, view.y);
        canvas->documentReplaced();
        if (parked)
            m_other.savedRevision = canvas->revision();
        else {
            m_savedRevision = canvas->revision();
            m_recognitionUnsaved = false;
        }
        Q_EMIT notice(tr("Page updated from another device."));
    }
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
    if (file.isEmpty()) {
        return {};
    }
    QString path;
    attempt([&] { path = toQ((*m_library)->import_pdf(toStd(folder), toStd(file), annotate)); });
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
    if (file.isEmpty()) {
        return;
    }
    m_importing = true;
    Q_EMIT importingChanged();
    Q_EMIT notice(tr("Importing %1…").arg(PlatformFiles::displayName(fileOrUrl)));
    (*m_importer)->start(toStd(file));
    m_importPoll.start();
}

void AppController::pollImport()
{
    if ((*m_importer)->busy())
        return;
    m_importPoll.stop();
    m_importing = false;
    Q_EMIT importingChanged();
    const ImportSummary summary = (*m_importer)->summary();
    if (!summary.ready) {
        (*m_importer)->discard();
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
    if (!attempt([&] { result = (*m_library)->finish_import(**m_importer, toStd(folder), toStd(name)); }))
        return;
    const QString root = toQ(result.root);
    if (!notebookName(root).isEmpty())
        m_expanded.insert(root);
    storeExpanded();
    refreshTree();
    refreshIndex();
    if (!result.page.empty())
        openInNewTab(toQ(result.page));
    locate(root);
    const QString warnings = toQ(result.warnings);
    const QString place = tr("Imported “%1” into %2.").arg(root.section(QLatin1Char('/'), -1), placeLabel(folder));
    Q_EMIT notice(warnings.isEmpty() ? place : place + QLatin1Char(' ') + warnings);
}

void AppController::cancelImport()
{
    (*m_importer)->discard();
}

bool AppController::exportPdf(const QString &fileOrUrl)
{
    if (!m_library || !m_canvas)
        return false;
    const QString target = PlatformFiles::writable(fileOrUrl);
    m_canvas->finishTextEditing();
    const QByteArray overlay = textOverlay();
    bool ok = attempt([&] {
        (*m_library)->export_pdf(toStd(target), m_canvas->engine(), bytes(overlay));
    });
    if (ok && !PlatformFiles::deliver(target, fileOrUrl)) {
        Q_EMIT errorOccurred(tr("The PDF couldn't be saved there."));
        ok = false;
    }
    if (ok)
        Q_EMIT notice(tr("Exported to %1").arg(PlatformFiles::displayName(fileOrUrl)));
    return ok;
}

bool AppController::exportFolder(const QString &folder, const QString &fileOrUrl)
{
    if (!m_library || !m_canvas)
        return false;
    m_canvas->finishTextEditing();
    if (!prepareClose())
        return false;
    rust::Vec<rust::String> pages;
    if (!attempt([&] { pages = (*m_library)->pages_in(toStd(folder)); }))
        return false;
    if (pages.empty()) {
        Q_EMIT errorOccurred(tr("There are no pages in “%1” to export.").arg(displayName(folder)));
        return false;
    }
    // Each page goes through the canvas engine, like a single page export.
    const QTemporaryDir dir;
    if (!dir.isValid())
        return false;
    const QString back = currentPage();
    rust::Vec<rust::String> parts;
    bool ok = true;
    for (const rust::String &page : pages) {
        const QString part = dir.filePath(QStringLiteral("%1.pdf").arg(parts.size()));
        ok = attempt([&] {
            (*m_library)->load_into(page, m_canvas->engine());
            (*m_library)->export_pdf(toStd(part), m_canvas->engine(), bytes(textOverlay()));
        });
        if (!ok)
            break;
        parts.push_back(toStd(part));
    }
    if (!back.isEmpty()) {
        openPage(back);
    } else {
        (*m_library)->close_page();
        unloadPage();
    }
    const QString target = PlatformFiles::writable(fileOrUrl);
    ok = ok && attempt([&] { merge_pdf_files(std::move(parts), toStd(target)); })
         && PlatformFiles::deliver(target, fileOrUrl);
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
    QSettings().setValue(m_notebookView ? QStringLiteral("tree/notebookFilter") : QStringLiteral("tree/filter"),
                         flags);
    Q_EMIT treeViewChanged();
    refreshTree();
}

void AppController::setNotebookView(bool on)
{
    if (on == m_notebookView)
        return;
    m_notebookView = on;
    QSettings().setValue(QStringLiteral("tree/notebooks"), on);
    Q_EMIT treeViewChanged();
    refreshTree();
}

void AppController::setTreeFocus(const QString &folder)
{
    QString &focus = m_notebookView ? m_notebookFocus : m_folderFocus;
    if (folder == focus)
        return;
    focus = folder;
    const QString key = m_notebookView ? QStringLiteral("tree/notebookFocus") : QStringLiteral("tree/focus");
    if (folder.isEmpty())
        QSettings().remove(key);
    else
        QSettings().setValue(key, folder);
    if (m_notebookView && !folder.isEmpty()) {
        // Its sections show open, as they do in the notebook list.
        m_expanded.insert(folder);
        storeExpanded();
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
    if (m_library && attempt([&] { (*m_library)->clear_recent(); }))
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
    if (m_library && attempt([&] { (*m_library)->set_pinned(toStd(path), pinned); }))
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
/// Files the system would run rather than show.
bool isRunnable(const QString &file)
{
    using namespace Qt::StringLiterals;
    static const QStringList kinds{
        u"exe"_s, u"com"_s, u"bat"_s, u"cmd"_s, u"scr"_s, u"pif"_s, u"msi"_s, u"msp"_s, u"lnk"_s, u"url"_s,
        u"hta"_s, u"js"_s, u"jse"_s, u"vbs"_s, u"vbe"_s, u"wsf"_s, u"wsh"_s, u"ps1"_s, u"psm1"_s, u"reg"_s,
        u"cpl"_s, u"jar"_s, u"appref-ms"_s, u"application"_s, u"desktop"_s, u"sh"_s, u"run"_s, u"appimage"_s,
        u"apk"_s, u"deb"_s, u"rpm"_s, u"flatpakref"_s, u"py"_s, u"pyw"_s};
    return kinds.contains(QFileInfo(file).suffix().toLower());
}
}

void AppController::openExternally(const QString &path, bool confirmed)
{
    if (!m_library)
        return;
    finishSaves();
    const QString file = toQ((*m_library)->absolute_path(toStd(path)));
    if (!confirmed && isRunnable(file)) {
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
    const QFileInfo info(toQ((*m_library)->absolute_path(toStd(path))));
    const QString folder = info.isDir() ? info.absoluteFilePath() : info.absolutePath();
    QDesktopServices::openUrl(QUrl::fromLocalFile(folder));
}

QString AppController::openFile(const QString &fileOrUrl)
{
    if (!m_library)
        return {};
    const QString readable = readableOrError(fileOrUrl);
    if (readable.isEmpty()) {
        return {};
    }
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
    const QString root = QFileInfo(libraryPath()).canonicalFilePath() + QLatin1Char('/');
    const QString file = info.canonicalFilePath();
    if (file.startsWith(root)) {
        QString rel = file.mid(root.size());
        if (suffix == u"svg")
            rel.chop(4);
        openInNewTab(rel);
        return {};
    }
    if (suffix == u"pdf")
        return QStringLiteral("pdf");
    const QString folder = defaultPageFolder();
    QString path;
    if (ensureFolder(folder))
        attempt([&] { path = toQ((*m_library)->import_page(toStd(folder), toStd(info.absoluteFilePath()))); });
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
    if (!m_search || query.trimmed().isEmpty())
        return out;
    const bool onPage = scope == u"page";
    if (onPage && currentPage().isEmpty())
        return out;
    // What was just written is found once this save is indexed.
    if (onPage && (m_dirty || m_recognitionUnsaved)) {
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
        snippet.replace(QChar(1), QStringLiteral("<b>")).replace(QChar(2), QStringLiteral("</b>"));
        // A notebook's own name tells more than the folders it is kept in.
        const QString path = toQ(h.path);
        QString location = toQ(h.location);
        const QString notebook = notebookOf(path);
        if (!notebook.isEmpty() && notebook != path) {
            const QString section = parentOf(path).mid(notebook.size() + 1);
            location = notebookName(notebook);
            if (!section.isEmpty())
                location += QStringLiteral(" › ") + QString(section).replace(QLatin1Char('/'), QStringLiteral(" › "));
        }
        out.append(QVariantMap{
            {QStringLiteral("path"), path},
            {QStringLiteral("title"), toQ(h.title)},
            {QStringLiteral("location"), location},
            {QStringLiteral("kind"), toQ(h.kind)},
            {QStringLiteral("page"), static_cast<qint64>(h.page)},
            {QStringLiteral("x"), h.x},
            {QStringLiteral("y"), h.y},
            {QStringLiteral("w"), h.w},
            {QStringLiteral("h"), h.h},
            {QStringLiteral("snippet"), snippet},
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
        out.append(QVariantMap{{QStringLiteral("tag"), QLatin1Char('#') + toQ(t.name)},
                               {QStringLiteral("pages"), static_cast<int>(t.pages)}});
    return out;
}

QVariantList AppController::pagesNamed(const QString &query)
{
    return m_search ? hitRows((*m_search)->pages_named(toStd(query), 200)) : QVariantList();
}

QString AppController::linkUrl(const QString &page, const QString &target, int sheet) const
{
    return m_library ? toQ((*m_library)->link_url(toStd(page), toStd(target), sheet)) : QString();
}

QStringList AppController::missingLinks(const QString &page, const QString &markdown) const
{
    QStringList out;
    if (m_library) {
        for (const rust::String &url : (*m_library)->missing_links(toStd(page), toStd(markdown)))
            out << toQ(url);
    }
    return out;
}

void AppController::followLink(const QString &page, const QString &url)
{
    if (!m_library || !m_canvas)
        return;
    const LinkTarget target = (*m_library)->link_target(toStd(page), toStd(url));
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
            m_canvas->focusSheet(target.sheet);
    }
}

void AppController::openWebLink(const QString &url)
{
    const QUrl address(url);
    static const QStringList schemes{QStringLiteral("http"), QStringLiteral("https"), QStringLiteral("mailto")};
    if (schemes.contains(address.scheme().toLower()) && !QDesktopServices::openUrl(address))
        Q_EMIT errorOccurred(tr("No program is set up to open %1.").arg(url));
}

rust::Vec<rust::String> AppController::linkedPages(const QString &path)
{
    return m_search ? (*m_search)->linked_pages(**m_library, toStd(path)) : rust::Vec<rust::String>();
}

void AppController::relinkPages(const rust::Vec<rust::String> &pages, const QString &from, const QString &to)
{
    auto relink = [&](CanvasEngine &engine, const QString &before, const QString &page) {
        if (!engine.follow_move(toStd(before), toStd(page), toStd(from), toStd(to)))
            return;
        const bool pdf = page.endsWith(QLatin1String(".pdf"), Qt::CaseInsensitive);
        const QByteArray texts = pdf ? textOverlay(engine) : QByteArray();
        (*m_library)->save_from(engine, bytes(texts), true);
        m_savePoll.start();
    };
    for (const rust::String &linked : pages) {
        const QString before = toQ(linked);
        const QString page = moved(before, from, to);
        attempt([&] {
            if (page == currentPage()) {
                relink(m_canvas->engine(), before, page);
                m_canvas->textsRewritten();
                m_savedRevision = m_canvas->revision();
            } else if (page == otherPage()) {
                (*m_library)->swap_open();
                const auto back = qScopeGuard([this] { (*m_library)->swap_open(); });
                relink(m_other.canvas->engine(), before, page);
                m_other.canvas->textsRewritten();
                m_other.savedRevision = m_other.canvas->revision();
            } else {
                rust::Box<CanvasEngine> engine = new_canvas_engine();
                (*m_library)->open_aside(toStd(page), *engine);
                const auto back = qScopeGuard([this] { (*m_library)->close_aside(); });
                relink(*engine, before, page);
            }
        });
    }
    finishSaves();
}

void AppController::openSearchHit(const QVariantMap &hit)
{
    if (!m_canvas)
        return;
    const QString path = hit.value(QStringLiteral("path")).toString();
    if (path != currentPage())
        openPage(path);
    if (path != currentPage())
        return;
    const double w = hit.value(QStringLiteral("w")).toDouble();
    if (w >= 0) {
        m_canvas->focusDocRect(QRectF(hit.value(QStringLiteral("x")).toDouble(),
                                      hit.value(QStringLiteral("y")).toDouble(), w,
                                      hit.value(QStringLiteral("h")).toDouble()));
    } else {
        m_canvas->focusSheet(hit.value(QStringLiteral("page")).toInt());
    }
}

namespace {
/// Tests: every line reads as this text.
QString testRecognizer()
{
#ifdef DUCTUS_TEST_HOOKS
    const QString fixed = qEnvironmentVariable("DUCTUS_TEST_RECOGNIZER");
    if (!fixed.isEmpty())
        return QStringLiteral("fixed:") + fixed;
#endif
    return {};
}
}

QString AppController::recognizerKind() const
{
    if (const QString fixed = testRecognizer(); !fixed.isEmpty())
        return fixed;
    return QSettings().value(QStringLiteral("hwr/search"), false).toBool() ? QStringLiteral("builtin")
                                                                            : QStringLiteral("off");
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
        kind = QStringLiteral("off");
    set_processor_share(QSettings().value(QStringLiteral("hwr/processor"), 50).toUInt());
    (*m_search)->read_scans(toStd(kind), toStd(Models::dir()), toStd(Models::languages()));
    m_indexTimer.start();
}

void AppController::recognizeOpenPage()
{
    if (!m_library || !m_canvas || !m_recognizer)
        return;
    const QString kind = recognizerKind();
    if (kind == u"off")
        return;
    if (kind == u"builtin" && !missingTextModel().isEmpty()) {
        setRecognitionStatus(tr("Download a handwriting model in Settings › Handwriting."));
        return;
    }
    set_processor_share(QSettings().value(QStringLiteral("hwr/processor"), 50).toUInt());
    // "text" reads with the models of all chosen languages.
    (*m_recognizer)->configure(toStd(kind), toStd(Models::dir()), "text");
    const QString lang = Models::languages();
    if ((*m_library)->queue_recognition(m_canvas->engine(), **m_recognizer, toStd(lang)) > 0)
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
    if (!m_canvas || m_converting)
        return;
    const bool math = kind == u"math";
    if (kind == u"page")
        m_canvas->selectAll();
    // "text" reads with the models of all chosen languages.
    const QString model = math ? QStringLiteral("math") : QStringLiteral("text");
    QString recognizer = testRecognizer();
    if (recognizer.isEmpty()) {
        recognizer = QStringLiteral("builtin");
        const QString missing = math ? (Models::installed(model) ? QString() : model) : missingTextModel();
        if (!missing.isEmpty()) {
            Q_EMIT modelsNeeded(missing);
            return;
        }
    }
    set_processor_share(QSettings().value(QStringLiteral("hwr/processor"), 50).toUInt());
    rust::Vec<LineJob> jobs = m_canvas->engine().selection_jobs(math);
    if (jobs.empty()) {
        Q_EMIT notice(tr("Select some handwriting first."));
        return;
    }
    m_conversionCanvas = m_canvas;
    m_conversionGeneration = m_canvas->documentGeneration();
    m_conversionRevision = m_canvas->revision();
    m_conversionSelection = toQ(m_canvas->engine().selected_ink_ids());
    m_convertMath = math;
    m_converting = true;
    Q_EMIT convertingChanged();
    Q_EMIT notice(tr("Reading the handwriting…"));
    (*m_converter)->start(toStd(recognizer), toStd(Models::dir()), toStd(model), toStd(Models::languages()),
                          std::move(jobs));
    m_convertPoll.start();
}

void AppController::pollConversion()
{
    const ConvertState state = (*m_converter)->state();
    if (state.busy)
        return;
    m_convertPoll.stop();
    m_converting = false;
    Q_EMIT convertingChanged();
    const QString error = toQ(state.error);
    if (!error.isEmpty())
        Q_EMIT errorOccurred(tr("The handwriting couldn't be read: %1").arg(error));
    else if (!m_canvas || m_canvas != m_conversionCanvas
             || m_canvas->documentGeneration() != m_conversionGeneration
             || m_canvas->revision() != m_conversionRevision || m_canvas->engine().is_drawing()
             || toQ(m_canvas->engine().selected_ink_ids()) != m_conversionSelection)
        Q_EMIT notice(tr("The page or selection changed. Your handwriting was left intact."));
    else if (!m_canvas->replaceInk(toQ(state.result), m_convertMath, toQ(state.strokes)))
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
    if (!m_recognizer || !m_library)
        return;
    // Counted before taking results, so a line finishing in between is not lost.
    const std::size_t left = (*m_recognizer)->pending();
    const rust::Vec<RecognitionResult> results = (*m_recognizer)->take_results();
    bool openPageChanged = false;
    for (const RecognitionResult &r : results) {
        bool open = false;
        attempt([&] {
            open = (*m_library)->apply_recognition(r.page, r.key, r.text, r.x, r.y, r.w, r.h, r.lang);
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
    if (left == 0 && m_recognitionUnsaved && (!m_dirty || autosaveDelay() > 0))
        queueSave();
    const QString error = toQ((*m_recognizer)->last_error());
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
    const QString token = QStringLiteral("ductus%1").arg(QRandomGenerator::global()->generate());
    const QString sender = bus.baseService().mid(1).replace(QLatin1Char('.'), QLatin1Char('_'));
    if (!m_screenshotRequest.isEmpty())
        bus.disconnect(QString(), m_screenshotRequest, QStringLiteral("org.freedesktop.portal.Request"),
                       QStringLiteral("Response"), this,
                       SLOT(onScreenshotResponse(uint, QVariantMap)));
    m_screenshotRequest = QStringLiteral("/org/freedesktop/portal/desktop/request/%1/%2").arg(sender, token);
    bus.connect(QStringLiteral("org.freedesktop.portal.Desktop"), m_screenshotRequest,
                QStringLiteral("org.freedesktop.portal.Request"), QStringLiteral("Response"), this,
                SLOT(onScreenshotResponse(uint, QVariantMap)));
    QDBusMessage call = QDBusMessage::createMethodCall(
        QStringLiteral("org.freedesktop.portal.Desktop"), QStringLiteral("/org/freedesktop/portal/desktop"),
        QStringLiteral("org.freedesktop.portal.Screenshot"), QStringLiteral("Screenshot"));
    call << QString() << QVariantMap{{QStringLiteral("interactive"), true},
                                     {QStringLiteral("handle_token"), token}};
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
    if (!QDesktopServices::openUrl(QUrl(QStringLiteral("ms-screenclip:")))) {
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
    if (response == 0 && results.contains(QStringLiteral("uri")))
        Q_EMIT screenshotTaken(results.value(QStringLiteral("uri")).toString());
    else if (response == 1)
        Q_EMIT screenshotCancelled();
    else
        Q_EMIT screenshotFailed(tr("The screenshot didn't work."));
}


QByteArray AppController::textOverlay()
{
    return textOverlay(m_canvas->engine());
}

QByteArray AppController::textOverlay(const CanvasEngine &engine)
{
    const rust::Vec<TextRow> texts = engine.texts_of_page();
    const rust::Vec<double> areas = (*m_library)->export_areas(engine);
    if (texts.empty() || areas.size() < 4)
        return {};
    // Text boxes only, one page per exported page; at 72 dpi a unit is a point.
    QByteArray out;
    QBuffer buffer(&out);
    buffer.open(QIODevice::WriteOnly);
    QPdfWriter writer(&buffer);
    writer.setResolution(72);
    writer.setPageMargins(QMarginsF());
    constexpr double pointsPerUnit = 0.75; // Document units are CSS pixels.
    auto pageSize = [&](std::size_t i) {
        return QPageSize(QSizeF(areas[i + 2] * pointsPerUnit, areas[i + 3] * pointsPerUnit),
                         QPageSize::Point, QString(), QPageSize::ExactMatch);
    };
    writer.setPageSize(pageSize(0));
    QPainter painter;
    if (!painter.begin(&writer))
        return {};
    for (std::size_t i = 0; i + 3 < areas.size(); i += 4) {
        if (i > 0) {
            writer.setPageSize(pageSize(i));
            writer.newPage();
        }
        const QRectF area(areas[i], areas[i + 1], areas[i + 2], areas[i + 3]);
        painter.save();
        painter.scale(pointsPerUnit, pointsPerUnit);
        painter.translate(-area.topLeft());
        painter.setClipRect(area);
        for (const TextRow &t : texts) {
            if (QRectF(t.x, t.y, t.width, t.height).intersects(area))
                paintTextBox(painter, t);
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
    m_canvas->finishTextEditing();
    const QByteArray overlay = textOverlay();
    if (!attempt([&] { job.emplace((*m_library)->print_job(m_canvas->engine(), bytes(overlay))); }))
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
    if (!m_library || !m_canvas || currentPage().isEmpty())
        return;
    saveNow();
    QPrinter printer(QPrinter::HighResolution);
    printer.setDocName(currentTitle());
    // Four values per page.
    const int pages = qMax(1, static_cast<int>((*m_library)->export_areas(m_canvas->engine()).size() / 4));
    QPrintDialog dialog(&printer);
    dialog.setOption(QAbstractPrintDialog::PrintPageRange);
    dialog.setMinMax(1, pages);
    printer.setFromTo(1, pages);
    if (dialog.exec() == QDialog::Accepted && paintPages(printer))
        Q_EMIT notice(tr("Sent to the printer."));
}

bool AppController::printToFile(const QString &fileOrUrl)
{
    if (!m_library || !m_canvas || currentPage().isEmpty())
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
    Q_EMIT notice(tr("Printing isn't available here. Export the page as a PDF and print it from another app."));
}

bool AppController::printToFile(const QString &)
{
    return false;
}
#endif
