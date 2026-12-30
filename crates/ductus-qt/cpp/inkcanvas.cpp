#include "ductus-qt/cpp/inkcanvas.h"
#include "ductus-qt/cpp/textmarks.h"
#include "ductus-qt/cpp/textpainter.h"
#include "ductus-qt/cpp/platformfiles.h"
#include "ductus-qt/cpp/rustconv.h"
#include "ductus-qt/src/ffi.cxxqt.h"

#include <QBuffer>
#include <QClipboard>
#include <QFile>
#include <QFileInfo>
#include <QGuiApplication>
#include <QImage>
#include <QImageReader>
#include <QMimeData>
#include <QUrl>
#include <QLineF>
#include <QNativeGestureEvent>
#include <QPainter>
#include <QPointingDevice>
#include <QQuickWindow>
#include <QSGImageNode>
#include <QSGTransformNode>
#include <QMetaMethod>
#include <QTabletEvent>
#include <QTouchEvent>
#include <QWheelEvent>
#include <private/qhighdpiscaling_p.h>
#include <qpa/qwindowsysteminterface.h>
#ifdef Q_OS_WIN
#include "ductus-qt/cpp/winframe.h"
#endif
#ifdef DUCTUS_WAYLAND
#include <QtWaylandClient/private/qwaylanddisplay_p.h>
#include <QtWaylandClient/private/qwaylandinputdevice_p.h>
#include <QtWaylandClient/private/qwaylandintegration_p.h>
#endif

#include <algorithm>
#include <cmath>
#include <string>

using namespace Qt::StringLiterals;

namespace {

constexpr double kWheelZoomStep = 1.15;
constexpr double kWheelScrollStep = 50.0;
// A finger that moves less than this, this quickly, tapped rather than scrolled.
constexpr double kTapSlop = 12.0;
constexpr qint64 kTapTime = 500;
constexpr double kMinZoom = 0.1;
constexpr double kMaxZoom = 10.0;
/// Larger pictures are scaled down to this many pixels on their long side.
constexpr int kMaxPictureSide = 4096;
/// Movement (logical px) that still counts as resting.
constexpr qreal kHoldSlop = 3.0;

PointerSample sampleAt(QPointF position, quint64 timestamp)
{
    return PointerSample{position.x(), position.y(), 0.0, false, 0.0, 0.0,
                         static_cast<std::uint32_t>(timestamp)};
}

/// A tile's position (each index within ±2^30) as a hash key.
quint64 tileKey(const TileInfo &t)
{
    constexpr quint64 mask = 0x7FFFFFFF;
    return ((quint64(quint32(t.x)) & mask) << 31) | (quint64(quint32(t.y)) & mask);
}

/// Stores a setting; false if it was that already.
template <typename T>
bool assign(T &member, const T &value)
{
    if (member == value)
        return false;
    member = value;
    return true;
}

/// Four numbers of the engine as a rectangle; null when it gave none.
QRectF rectAt(const rust::Vec<double> &r, std::size_t from = 0)
{
    return r.size() >= from + 4 ? QRectF(r[from], r[from + 1], r[from + 2], r[from + 3]) : QRectF();
}

constexpr QColor LaserRed(255, 31, 31);
QImage penTipImage(qreal radius, qreal dpr, bool eraser, const QColor &color);

/// The laser's dot, for a mouse to point with.
QCursor laserCursor()
{
    const qreal dpr = qGuiApp->devicePixelRatio();
    QPixmap dot = QPixmap::fromImage(penTipImage(6, dpr, false, LaserRed));
    dot.setDevicePixelRatio(dpr);
    return QCursor(dot);
}

std::uint8_t engineTool(InkCanvas::Tool tool)
{
    switch (tool) {
    case InkCanvas::Hand:
        return 4;
    case InkCanvas::Space:
        return 5;
    case InkCanvas::Laser:
        return 6;
    default:
        return static_cast<std::uint8_t>(tool);
    }
}

// On Wayland a pen gets the mouse's cursor, which Qt only updates while the mouse is over the window.
void setPenCursor(QWindow *window, const QCursor &cursor)
{
#ifdef DUCTUS_WAYLAND
    auto *integration = QtWaylandClient::QWaylandIntegration::instance();
    if (!integration || !QGuiApplication::platformName().startsWith(u"wayland"))
        return;
    for (QtWaylandClient::QWaylandInputDevice *seat : integration->display()->inputDevices())
        seat->setCursor(&cursor, {}, qCeil(window->devicePixelRatio()));
#else
    Q_UNUSED(window);
    Q_UNUSED(cursor);
#endif
}

#ifdef Q_OS_WIN
// Qt on Windows reads a pen's buttons from the mouse, which lags behind the pen: a lifted pen still
// holds the left button until it moves on, or for good once it leaves. A tap on a button then never
// clicks and the next touch is no press. Windows' own pen-down and pen-up messages decide instead.
QEvent::Type penContactType(const QTabletEvent *event)
{
    static bool down = false;
    const int change = WinPen::contactChangeAt(event->timestamp());
    // A side button pressed in the air is a press too, of the right button rather than the tip.
    const bool contact = change != 0 ? change > 0
                         : down       ? event->type() != QEvent::TabletRelease
                                      : event->type() == QEvent::TabletPress
                                            && event->button() == Qt::LeftButton;
    const QEvent::Type type = contact == down ? QEvent::TabletMove
                              : contact       ? QEvent::TabletPress
                                              : QEvent::TabletRelease;
    down = contact;
    return type;
}

// Returned as a prvalue: tablet events can't be copied or moved.
QTabletEvent penEventAs(const QTabletEvent *event, QEvent::Type type)
{
    const bool contact = type != QEvent::TabletRelease
        && (type == QEvent::TabletPress || event->buttons() != Qt::NoButton);
    const Qt::MouseButtons held = event->buttons() ? event->buttons() : Qt::MouseButtons(Qt::LeftButton);
    const Qt::MouseButton button = type == QEvent::TabletMove ? Qt::NoButton
                                   : held & Qt::RightButton   ? Qt::RightButton
                                                              : Qt::LeftButton;
    return QTabletEvent(type, event->pointingDevice(), event->position(), event->globalPosition(),
                        contact ? event->pressure() : 0.0, event->xTilt(), event->yTilt(),
                        event->tangentialPressure(), event->rotation(), event->z(), event->modifiers(),
                        button, contact ? held : Qt::NoButton);
}
#endif

#ifndef Q_OS_WIN
// The same event as a move, with the buttons still held.
QTabletEvent tabletMoveFrom(const QTabletEvent *event)
{
    return QTabletEvent(QEvent::TabletMove, event->pointingDevice(), event->position(),
                        event->globalPosition(), event->pressure(), event->xTilt(), event->yTilt(),
                        event->tangentialPressure(), event->rotation(), event->z(), event->modifiers(),
                        Qt::NoButton, event->buttons());
}
#endif

#ifdef Q_OS_WIN
// UI tests run offscreen, without the native messages.
bool nativePen()
{
    static const bool native = QGuiApplication::platformName() == u"windows";
    return native;
}
#endif

// The side buttons held, from Qt's own button bits except on Windows (see WinPen::barrelHeld).
Qt::MouseButtons sideButtons(const QTabletEvent *event)
{
#ifdef Q_OS_WIN
    if (nativePen())
        return WinPen::barrelHeld() ? Qt::RightButton : Qt::NoButton;
#endif
    return event->buttons() & (firstPenButton() | secondPenButton());
}

bool isMouse(const QPointerEvent *event)
{
    const auto *device = event->pointingDevice();
    return device
        && (device->type() == QInputDevice::DeviceType::Mouse
            || device->type() == QInputDevice::DeviceType::TouchPad);
}

}

InkCanvas::InkCanvas(QQuickItem *parent)
    : QQuickItem(parent)
    , m_engine(new_canvas_engine())
    , m_penColor(0x1a, 0x1a, 0x1f)
{
    // The first pen of the pen bar.
    m_engine->set_pen_color(m_penColor.redF(), m_penColor.greenF(), m_penColor.blueF(), 1);
    m_engine->set_pen_width(1.5);
    s_canvases << this;
    // Qt tells the application, not a window, when the pen goes out of reach.
    qApp->installEventFilter(this);
    setFlag(ItemHasContents);
    setAcceptedMouseButtons(Qt::LeftButton | Qt::MiddleButton);
    setAcceptHoverEvents(true);
    setAcceptTouchEvents(true);
    setFlag(ItemAcceptsDrops);
    connect(QGuiApplication::clipboard(), &QClipboard::dataChanged, this,
            [this] { m_systemClipboardNewer = true; });
    setCursor(Qt::CrossCursor);
    m_engine->set_eraser_whole_strokes(m_eraserWholeStrokes);

    m_settleTimer.setSingleShot(true);
    m_settleTimer.setInterval(150);
    connect(&m_settleTimer, &QTimer::timeout, this, [this] {
        m_engine->settle();
        repaint();
    });

    m_markTimer.setSingleShot(true);
    m_markTimer.setInterval(2500);
    connect(&m_markTimer, &QTimer::timeout, this, [this] {
        m_engine->clear_mark();
        repaint();
    });

    m_holdTimer.setSingleShot(true);
    m_holdTimer.setInterval(m_holdDelay);
    connect(&m_holdTimer, &QTimer::timeout, this, &InkCanvas::onHold);

    // Bright for a moment, then it fades.
    m_laserFade.setStartValue(1.0F);
    m_laserFade.setKeyValueAt(0.6, 1.0F);
    m_laserFade.setEndValue(0.0F);
    m_laserFade.setDuration(1500);
    connect(&m_laserFade, &QVariantAnimation::valueChanged, this, [this](const QVariant &strength) {
        m_engine->set_laser_strength(strength.toFloat());
        repaint();
    });

    m_printoutPoll.setInterval(50);
    connect(&m_printoutPoll, &QTimer::timeout, this, &InkCanvas::pollPrintout);

    m_penSeen.invalidate();
}

InkCanvas::~InkCanvas()
{
    s_canvases.removeAll(this);
    hideCursor(false);
}

InkCanvas::Tool InkCanvas::tool() const
{
    if (m_itemTool >= 0)
        return static_cast<Tool>(m_itemTool);
    // The engine counts on after the lasso, without text and math.
    const std::uint8_t engineTool = m_engine->tool();
    switch (engineTool) {
    case 4:
        return Hand;
    case 5:
        return Space;
    case 6:
        return Laser;
    default:
        return static_cast<Tool>(engineTool);
    }
}

void InkCanvas::setTool(Tool tool)
{
    if (tool == this->tool())
        return;
    if (!m_switchingTool)
        m_toolBeforeSwitch = -1;
    m_itemTool = tool == Text || tool == Math || tool == SelectText ? tool : -1;
    m_engine->clear_text_selection();
    updateTextSelection();
    if (m_itemTool < 0)
        m_engine->set_tool(engineTool(tool));
    else
        clearSelection();
    m_overLink = false;
    showCursor();
    Q_EMIT toolChanged();
    Q_EMIT shownToolChanged();
}

void InkCanvas::showCursor()
{
    const Tool tool = this->tool();
    setCursor(m_overLink           ? QCursor(Qt::PointingHandCursor)
              : tool == Hand       ? QCursor(Qt::OpenHandCursor)
              : tool == Space      ? QCursor(Qt::SplitVCursor)
              : tool == SelectText ? QCursor(Qt::IBeamCursor)
              : tool == Laser      ? laserCursor()
                                   : QCursor(Qt::CrossCursor));
}

int TextBoxModel::rowCount(const QModelIndex &parent) const
{
    return parent.isValid() ? 0 : static_cast<int>(m_rows.size());
}

namespace {
using Box = TextBoxModel::Row;
struct Column { const char *name; QVariant (*value)(const Box &); };

constexpr Column Columns[] = {
    {"textId", [](const Box &b) -> QVariant { return b.id; }},
    {"markdown", [](const Box &b) -> QVariant { return b.markdown; }},
    {"boxX", [](const Box &b) -> QVariant { return b.box.x(); }},
    {"boxY", [](const Box &b) -> QVariant { return b.box.y(); }},
    {"boxWidth", [](const Box &b) -> QVariant { return b.box.width(); }},
    {"boxHeight", [](const Box &b) -> QVariant { return b.box.height(); }},
    {"boxAngle", [](const Box &b) -> QVariant { return b.angle; }},
    {"zoomScale", [](const Box &b) -> QVariant { return b.zoomScale; }},
    {"docScale", [](const Box &b) -> QVariant { return b.docScale; }},
    {"selected", [](const Box &b) -> QVariant { return b.selected; }},
    {"stack", [](const Box &b) -> QVariant { return b.stack; }},
};
}

QVariant TextBoxModel::data(const QModelIndex &index, int role) const
{
    const int column = role - Qt::UserRole;
    if (!index.isValid() || index.row() >= m_rows.size() || column < 0 || column >= int(std::size(Columns)))
        return {};
    return Columns[column].value(m_rows.at(index.row()));
}

QHash<int, QByteArray> TextBoxModel::roleNames() const
{
    QHash<int, QByteArray> names;
    int role = Qt::UserRole;
    for (const Column &column : Columns)
        names.insert(role++, column.name);
    return names;
}

void TextBoxModel::setRows(QList<Row> rows)
{
    if (rows == m_rows)
        return;
    // Same boxes in the same order: update in place, so an editor keeps its state.
    if (std::equal(rows.cbegin(), rows.cend(), m_rows.cbegin(), m_rows.cend(),
                   [](const Row &a, const Row &b) { return a.id == b.id; })) {
        m_rows = std::move(rows);
        Q_EMIT dataChanged(index(0), index(static_cast<int>(m_rows.size()) - 1));
        return;
    }
    beginResetModel();
    m_rows = std::move(rows);
    endResetModel();
}

void InkCanvas::repaint()
{
    update();
    Q_EMIT repainted();
}

void InkCanvas::refreshTexts()
{
    if (assign(m_bands, static_cast<int>(m_engine->bands())))
        Q_EMIT bandsChanged();
    if (assign(m_mathDraftRect, rectAt(m_engine->math_draft_rect())))
        Q_EMIT mathDraftChanged();
    const rust::Vec<TextRow> rows = m_engine->text_rows();
    const double zoom = m_engine->zoom();
    QList<TextBoxModel::Row> out;
    out.reserve(static_cast<qsizetype>(rows.size()));
    for (const TextRow &r : rows) {
        out.append({static_cast<qint64>(r.id),
                    toQ(r.markdown),
                    QRectF(r.x, r.y, r.width, r.height), r.angle, r.scale, r.scale / zoom, r.selected, r.z});
    }
    m_texts.setRows(std::move(out));
}

QPointF InkCanvas::toScreen(QPointF docPoint) const
{
    const qreal zoom = m_engine->zoom();
    return {docPoint.x() * zoom + m_engine->offset_x(), docPoint.y() * zoom + m_engine->offset_y()};
}

QPointF InkCanvas::toDoc(QPointF itemPoint) const
{
    const rust::Vec<double> p = m_engine->to_doc(itemPoint.x(), itemPoint.y());
    return {p[0], p[1]};
}

qint64 InkCanvas::addText(QPointF docTopLeft, qreal docWidth, qreal docHeight,
                          const QString &markdown)
{
    const qint64 id = static_cast<qint64>(m_engine->add_text(
        docTopLeft.x(), docTopLeft.y(), docWidth, docHeight, toStd(markdown)));
    afterEdit();
    return id;
}

bool InkCanvas::setText(qint64 id, const QString &markdown, qreal docHeight)
{
    const bool changed =
        m_engine->set_text(static_cast<std::uint64_t>(id), toStd(markdown), docHeight);
    afterEdit();
    return changed;
}

void InkCanvas::beginMath(QPointF position, const QString &syntax)
{
    // The formula takes the pen's color, so it matches the notes around it.
    m_engine->begin_math(position.x(), position.y(), toStd(syntax), m_penColor.redF(),
                         m_penColor.greenF(), m_penColor.blueF());
    afterEdit();
}

QStringList InkCanvas::editMath(qint64 id)
{
    const rust::Vec<rust::String> found = m_engine->edit_math(static_cast<std::uint64_t>(id));
    QStringList out;
    for (const rust::String &s : found)
        out << toQ(s);
    afterEdit();
    return out;
}

QString InkCanvas::setMathDraft(const QString &source, const QString &syntax)
{
    const rust::String problem = m_engine->set_math_draft(toStd(source), toStd(syntax));
    afterEdit();
    return toQ(problem);
}

bool InkCanvas::commitMath()
{
    const bool changed = m_engine->commit_math();
    afterEdit();
    return changed;
}

void InkCanvas::focusDocRect(const QRectF &rect)
{
    m_engine->focus_rect(rect.x(), rect.y(), rect.width(), rect.height());
    m_markTimer.start();
    viewMoved();
}

void InkCanvas::focusSheet(int index)
{
    if (index < 0)
        return;
    m_engine->focus_sheet(static_cast<std::size_t>(index));
    viewMoved();
}

void InkCanvas::jumpToSheet(int index)
{
    if (index < 0 || index >= m_sheetCount)
        return;
    m_engine->remember_view();
    focusSheet(index);
}

void InkCanvas::goBack()
{
    m_engine->go_back();
    viewMoved();
}

void InkCanvas::stayHere()
{
    m_engine->forget_views();
    updateSheets();
}

void InkCanvas::reveal(const QRectF &area)
{
    constexpr qreal Margin = 24;
    // Its start matters more than its end where both don't fit.
    const auto shift = [](qreal from, qreal to, qreal room) {
        return from < Margin ? Margin - from
             : to > room - Margin ? qMax(room - Margin - to, Margin - from) : 0.0;
    };
    const QPointF by(shift(area.left(), area.right(), width()), shift(area.top(), area.bottom(), height()));
    if (by.isNull())
        return;
    m_engine->pan_by(by.x(), by.y());
    viewMoved();
}

void InkCanvas::turnPage(int step)
{
    if (m_sheetCount > 0) {
        focusSheet(qBound(0, m_currentSheet + step, m_sheetCount - 1));
        return;
    }
    m_engine->pan_by(0, -step * height() * 0.85);
    viewMoved();
}

void InkCanvas::focusBookmark(int index)
{
    if (index < 0)
        return;
    m_engine->focus_bookmark(static_cast<std::size_t>(index));
    viewMoved();
}

void InkCanvas::cancelMath()
{
    m_engine->cancel_math();
    afterEdit();
}

void InkCanvas::setTextHeight(qint64 id, qreal docHeight)
{
    m_engine->set_text_height(static_cast<std::uint64_t>(id), docHeight);
    refreshTexts();
    // A taller box may reach items stacked on it.
    repaint();
}

void InkCanvas::setPenColor(const QColor &color)
{
    if (!assign(m_penColor, color))
        return;
    m_engine->set_pen_color(color.redF(), color.greenF(), color.blueF(), color.alphaF());
    Q_EMIT penColorChanged();
    repaint();
}

void InkCanvas::setPenPattern(const QString &pattern)
{
    if (!assign(m_penPattern, pattern))
        return;
    m_engine->set_pen_pattern(toStd(pattern));
    Q_EMIT penPatternChanged();
}

void InkCanvas::setHighlighterColor(const QColor &color)
{
    if (!assign(m_highlighterColor, color))
        return;
    m_engine->set_highlighter(color.redF(), color.greenF(), color.blueF(), m_highlighterWidth);
    Q_EMIT highlighterChanged();
}

void InkCanvas::setHighlighterWidth(qreal width)
{
    if (qFuzzyCompare(width, m_highlighterWidth))
        return;
    m_highlighterWidth = width;
    m_engine->set_highlighter(m_highlighterColor.redF(), m_highlighterColor.greenF(),
                              m_highlighterColor.blueF(), width);
    Q_EMIT highlighterChanged();
}

qreal InkCanvas::penWidth() const
{
    return m_engine->pen_width();
}

void InkCanvas::setPenWidth(qreal width)
{
    if (qFuzzyCompare(width, penWidth()))
        return;
    m_engine->set_pen_width(width);
    Q_EMIT penWidthChanged();
}

bool InkCanvas::fingerDrawing() const
{
    return m_engine->finger_draws();
}

void InkCanvas::setFingerDrawing(bool on)
{
    if (on == fingerDrawing())
        return;
    m_engine->set_finger_draws(on);
    Q_EMIT fingerDrawingChanged();
}

bool InkCanvas::canUndo() const
{
    return m_engine->can_undo() || m_pageUndo;
}

bool InkCanvas::canRedo() const
{
    return m_engine->can_redo() || m_pageRedo;
}

qreal InkCanvas::zoom() const
{
    return m_engine->zoom();
}

void InkCanvas::undo()
{
    if (!m_engine->can_undo() && m_pageUndo) {
        Q_EMIT pageStepRequested(false);
        return;
    }
    m_engine->undo();
    afterEdit();
}

void InkCanvas::redo()
{
    if (!m_engine->can_redo() && m_pageRedo) {
        Q_EMIT pageStepRequested(true);
        return;
    }
    m_engine->redo();
    afterEdit();
}

void InkCanvas::setPageSteps(bool undo, bool redo)
{
    if (undo == m_pageUndo && redo == m_pageRedo)
        return;
    m_pageUndo = undo;
    m_pageRedo = redo;
    Q_EMIT historyChanged();
}

bool InkCanvas::clear()
{
    const bool cleared = m_engine->clear();
    afterEdit();
    return cleared;
}

void InkCanvas::resetView()
{
    m_engine->reset_view();
    viewMoved();
}

int InkCanvas::fit() const
{
    return m_engine->fit();
}

void InkCanvas::setFit(int fit)
{
    fit = qBound(0, fit, 2);
    if (fit == this->fit())
        return;
    m_engine->set_fit(static_cast<std::uint8_t>(fit));
    viewMoved();
}

QVariantList InkCanvas::contents() const
{
    QVariantList out;
    for (const ContentsRow &row : m_engine->contents())
        out << QVariantMap{{u"depth"_s, int(row.depth)},
                           {u"title"_s,
                            toQ(row.title)},
                           {u"sheet"_s, int(row.sheet)}};
    return out;
}

void InkCanvas::setRuler(QPointF center, qreal degrees, qreal length, qreal width)
{
    m_engine->set_ruler(center.x(), center.y(), degrees, length, width);
}

void InkCanvas::setRulerVisible(bool on)
{
    if (!assign(m_rulerVisible, on))
        return;
    Q_EMIT rulerVisibleChanged();
}

void InkCanvas::updateSheets()
{
    if (assign(m_fit, static_cast<int>(m_engine->fit())))
        Q_EMIT fitChanged();
    const bool count = assign(m_sheetCount, static_cast<int>(m_engine->sheet_count()));
    const bool current = assign(m_currentSheet, m_engine->sheet_in_view());
    const bool before = assign(m_sheetBefore, m_engine->sheet_before());
    if (count || current || before)
        Q_EMIT sheetsChanged();
}

void InkCanvas::updateBookmarks()
{
    QVariantList bookmarks;
    for (const BookmarkRow &row : m_engine->bookmarks())
        bookmarks << QVariantMap{
            {u"title"_s,
             toQ(row.title)},
            {u"sheet"_s, int(row.sheet)}};
    if (!assign(m_bookmarks, bookmarks))
        return;
    Q_EMIT bookmarksChanged();
}

void InkCanvas::updateTextSelection()
{
    const rust::Vec<double> ends = m_engine->text_selection_ends();
    const bool start = assign(m_textSelectionStart, rectAt(ends));
    const bool end = assign(m_textSelectionEnd, rectAt(ends, 4));
    if (start || end)
        Q_EMIT textSelectionChanged();
}

/// False away from any text, where the page scrolls instead.
bool InkCanvas::beginTextSelection(QPointF position)
{
    const bool again = m_textPressTime.isValid() && m_textPressTime.elapsed() < 400
        && QLineF(position, m_textPress).length() < kTapSlop;
    m_textPress = position;
    m_textPressTime.start();
    const bool on = again ? m_engine->select_word(position.x(), position.y())
                          : m_engine->begin_text_selection(position.x(), position.y());
    m_selectingText = on && !again;
    updateTextSelection();
    Q_EMIT textSelectionChanged();
    return on;
}

void InkCanvas::moveTextSelection(QPointF position)
{
    m_engine->extend_text_selection(position.x(), position.y());
    updateTextSelection();
    repaint();
}

void InkCanvas::endTextSelection()
{
    m_selectingText = false;
    Q_EMIT textSelectionChanged();
}

void InkCanvas::grabTextSelection(bool first)
{
    m_engine->grab_text_selection(first);
}

QString InkCanvas::selectedText() const
{
    const rust::String text = m_engine->selected_text();
    return toQ(text);
}

void InkCanvas::highlightSelectedText(const QColor &color)
{
    m_engine->highlight_selected_text(color.redF(), color.greenF(), color.blueF());
    afterEdit();
}

int InkCanvas::toggleBookmark(int sheet)
{
    const int added = m_engine->toggle_bookmark(sheet);
    afterEdit();
    return added;
}

void InkCanvas::renameBookmark(int index, const QString &title)
{
    m_engine->rename_bookmark(static_cast<std::size_t>(index), toStd(title));
    afterEdit();
}

void InkCanvas::removeBookmark(int index)
{
    m_engine->remove_bookmark(static_cast<std::size_t>(index));
    afterEdit();
}

void InkCanvas::zoomBy(qreal factor)
{
    zoomAround({width() / 2, height() / 2}, factor);
}

void InkCanvas::zoomAround(QPointF p, qreal factor)
{
    m_engine->zoom_around(p.x(), p.y(), m_engine->zoom() * factor);
    viewMoved();
}

void InkCanvas::setEraserWholeStrokes(bool on)
{
    if (!assign(m_eraserWholeStrokes, on))
        return;
    m_engine->set_eraser_whole_strokes(on);
    Q_EMIT eraserWholeStrokesChanged();
}

void InkCanvas::setEraserSize(int radius)
{
    radius = qBound(2, radius, 80);
    if (!assign(m_eraserSize, radius))
        return;
    m_engine->set_eraser_size(radius);
    repaint();
    Q_EMIT eraserSizeChanged();
}

void InkCanvas::setShapeAssist(bool on)
{
    if (!assign(m_shapeAssist, on))
        return;
    if (!on)
        m_holdTimer.stop();
    Q_EMIT shapeAssistChanged();
}

bool InkCanvas::replaceInk(const QString &content, bool math, const QString &strokes)
{
    const rust::Vec<double> added = m_engine->replace_ink(toStd(content), math, toStd(strokes));
    if (added.empty())
        return false;
    afterEdit();
    // The result opens in its editor, so a misread is fixed right away.
    const auto id = static_cast<qint64>(added[0]);
    const QPointF end = toScreen(QPointF(added[1], added[2])) - QPointF(2, 2);
    setTool(math ? Math : Text);
    if (math)
        Q_EMIT mathRequested(end, id);
    else
        Q_EMIT textRequested(end, id);
    return true;
}

void InkCanvas::selectAll()
{
    if (tool() == SelectText) {
        m_engine->select_sheet_text();
        updateTextSelection();
        repaint();
        return;
    }
    setTool(Lasso);
    m_engine->select_all();
    afterEdit();
}

void InkCanvas::clearSelection()
{
    m_engine->clear_selection();
    m_engine->clear_text_selection();
    afterEdit();
}

void InkCanvas::deleteSelection()
{
    m_engine->delete_selection();
    afterEdit();
}

void InkCanvas::copySelection()
{
    if (textSelected()) {
        QGuiApplication::clipboard()->setText(selectedText());
        return;
    }
    m_engine->copy_selection();
    m_systemClipboardNewer = false;
}

void InkCanvas::copySelectionAsPicture()
{
    // 200 dpi; document units are 1/96 inch.
    const SelectionPicture shot = m_engine->selection_picture(200.0 / 96.0);
    if (shot.picture.width == 0)
        return;
    QImage image = QImage(shot.picture.pixels.data(), int(shot.picture.width), int(shot.picture.height),
                          int(shot.picture.width) * 4, QImage::Format_RGBA8888_Premultiplied)
                       .copy();
    QPainter painter(&image);
    painter.setRenderHint(QPainter::Antialiasing);
    painter.scale(shot.scale, shot.scale);
    painter.translate(-shot.x, -shot.y);
    for (const TextRow &text : m_engine->texts_of_page())
        if (m_engine->is_selected(text.id))
            paintTextBox(painter, text);
    painter.end();
    QGuiApplication::clipboard()->setImage(image);
    m_systemClipboardNewer = true;
    Q_EMIT notice(tr("Copied as a picture."), false);
}

void InkCanvas::cutSelection()
{
    m_engine->cut_selection();
    m_systemClipboardNewer = false;
    afterEdit();
}

/// The first picture file among what was copied or dropped, or "".
static QString pictureFile(const QMimeData *mime)
{
    for (const QUrl &url : mime->urls())
        if (url.isLocalFile() && !QImageReader::imageFormat(url.toLocalFile()).isEmpty())
            return url.toLocalFile();
    return {};
}

static bool hasPicture(const QMimeData *mime)
{
    return mime->hasImage() || !pictureFile(mime).isEmpty();
}

void InkCanvas::paste()
{
    // A picture copied after the last ink copy wins; if it fails, no ink is pasted either.
    const QMimeData *mime = QGuiApplication::clipboard()->mimeData();
    if ((m_systemClipboardNewer || !m_engine->can_paste()) && mime && hasPicture(mime)) {
        insertFromMime(mime, QPointF(qQNaN(), qQNaN()));
        return;
    }
    if (!m_engine->can_paste())
        return;
    setTool(Lasso);
    m_engine->paste();
    afterEdit();
}

bool InkCanvas::insertImage(const QImage &image, QPointF at)
{
    if (image.isNull())
        return false;
    QImage picture = image;
    if (qMax(picture.width(), picture.height()) > kMaxPictureSide)
        picture = picture.scaled(kMaxPictureSide, kMaxPictureSide, Qt::KeepAspectRatio,
                                 Qt::SmoothTransformation);
    QByteArray png;
    QBuffer buffer(&png);
    buffer.open(QIODevice::WriteOnly);
    if (!picture.save(&buffer, "PNG"))
        return false;
    if (std::isnan(at.x()))
        at = QPointF(width() / 2, height() / 2);
    const bool ok = m_engine->insert_picture(
        bytes(png),
        at.x(), at.y());
    if (ok) {
        Q_EMIT toolChanged();
        afterEdit();
    }
    return ok;
}

bool InkCanvas::insertImageFile(const QString &fileOrUrl, QPointF at)
{
    const QString file = PlatformFiles::readable(fileOrUrl);
    QImageReader reader(file);
    reader.setAutoTransform(true); // Photos taken sideways.
    const QImage image = reader.read();
    if (image.isNull()) {
        Q_EMIT notice(tr("%1 isn't a picture Ductus can read.").arg(PlatformFiles::displayName(fileOrUrl)), true);
        return false;
    }
    return insertImage(image, at);
}

bool InkCanvas::insertPdfFile(const QString &fileOrUrl)
{
    if (m_engine->printout_busy())
        return false;
    QFile file(PlatformFiles::readable(fileOrUrl));
    const QByteArray pdf = file.open(QIODevice::ReadOnly) ? file.readAll() : QByteArray();
    m_engine->start_printout(bytes(pdf));
    m_printoutName = PlatformFiles::displayName(fileOrUrl);
    m_printoutPoll.start();
    return true;
}

void InkCanvas::pollPrintout()
{
    const PrintoutState state = m_engine->take_printout(width() / 2, height() / 2);
    if (!state.done)
        return;
    m_printoutPoll.stop();
    if (state.error) {
        Q_EMIT notice(tr("%1 isn't a PDF Ductus can read.").arg(m_printoutName), true);
        return;
    }
    Q_EMIT toolChanged();
    afterEdit();
    if (state.placed < state.total)
        Q_EMIT notice(tr("The first %1 of %2 pages are in. For the whole PDF, import it as note pages.")
                          .arg(state.placed)
                          .arg(state.total),
                      false);
}

bool InkCanvas::insertFromMime(const QMimeData *mime, QPointF at)
{
    if (mime->hasImage())
        return insertImage(qvariant_cast<QImage>(mime->imageData()), at);
    const QString file = pictureFile(mime);
    return !file.isEmpty() && insertImageFile(file, at);
}

void InkCanvas::dragEnterEvent(QDragEnterEvent *event)
{
    if (hasPicture(event->mimeData()))
        event->acceptProposedAction();
    else
        event->ignore();
}

void InkCanvas::dragMoveEvent(QDragMoveEvent *event)
{
    event->acceptProposedAction();
}

void InkCanvas::dropEvent(QDropEvent *event)
{
    if (insertFromMime(event->mimeData(), event->position()))
        event->acceptProposedAction();
}

void InkCanvas::recolorSelection(const QColor &color)
{
    m_engine->recolor_selection(color.redF(), color.greenF(), color.blueF(), color.alphaF());
    afterEdit();
}

void InkCanvas::flipSelection(bool horizontal)
{
    m_engine->flip_selection(horizontal);
    afterEdit();
}

void InkCanvas::rotateSelection(int quarterTurns)
{
    m_engine->rotate_selection(quarterTurns);
    afterEdit();
}

void InkCanvas::reorderSelection(int mode)
{
    m_engine->reorder_selection(static_cast<std::uint8_t>(mode));
    afterEdit();
}

void InkCanvas::trackHold(QPointF position)
{
    if (!m_shapeAssist)
        return;
    // Pens jitter a little even when held still.
    if (!m_holdTimer.isActive() || QLineF(position, m_holdAnchor).length() > kHoldSlop) {
        m_holdAnchor = position;
        m_holdTimer.start();
    }
}

void InkCanvas::onHold()
{
    if (m_engine->is_drawing() && !m_engine->hold().empty())
        repaint();
}

void InkCanvas::updateSelection()
{
    const int count = static_cast<int>(m_engine->selection_count());
    const bool changed = assign(m_selectionCount, count);
    const bool rect = assign(m_selectionRect, rectAt(m_engine->selection_rect()));
    const bool ink = assign(m_selectionHasInk, count > 0 && m_engine->selection_has_ink());
    const bool flips = assign(m_selectionFlips, count > 0 && m_engine->selection_flips());
    if (changed || rect || ink || flips)
        Q_EMIT selectionChanged();
}

/// Reads what the engine shows at the current view.
void InkCanvas::updateShown()
{
    updateSelection();
    refreshTexts();
    updateSheets();
    updateTextSelection();
}

void InkCanvas::afterEdit()
{
    updateShown();
    updateBookmarks();
    if (m_engine->revision() != m_revision) {
        m_revision = m_engine->revision();
        Q_EMIT historyChanged();
        Q_EMIT pageStyleChanged();
        Q_EMIT edited();
    }
    repaint();
}

void InkCanvas::showReplay(quint64 recording, quint32 ms)
{
    m_replaying = recording != 0;
    m_engine->set_replay(recording, ms);
    // Not while the user writes: the page would slip away under the pen.
    if (m_replaying && m_followReplay && !m_engine->is_drawing() && m_engine->follow_replay()) {
        viewMoved();
        return;
    }
    updateShown();
    repaint();
}

void InkCanvas::textsRewritten()
{
    m_revision = m_engine->revision();
    refreshTexts();
    repaint();
}

quint64 InkCanvas::revision() const
{
    return m_engine->revision();
}

void InkCanvas::documentReplaced()
{
    ++m_documentGeneration;
    // A printout still rendering was meant for the page before.
    m_engine->cancel_printout();
    m_printoutPoll.stop();
    m_revision = m_engine->revision();
    m_pageUndo = m_pageRedo = false;
    updateShown();
    updateBookmarks();
    Q_EMIT documentOpened();
    Q_EMIT historyChanged();
    Q_EMIT pageStyleChanged();
    Q_EMIT viewChanged();
    repaint();
}

QString InkCanvas::pageKind() const
{
    return toQ(m_engine->page_kind());
}

bool InkCanvas::pageLandscape() const
{
    return m_engine->page_landscape();
}

QString InkCanvas::pagePattern() const
{
    return toQ(m_engine->page_pattern());
}

int InkCanvas::pageSpacing() const
{
    return m_engine->page_spacing();
}

void InkCanvas::setPageSpacing(int level)
{
    if (level == pageSpacing())
        return;
    m_engine->set_page_spacing(static_cast<std::uint8_t>(qBound(0, level, 2)));
    afterEdit();
}

void InkCanvas::setPageStyle(const QString &kind, bool landscape, const QString &pattern)
{
    const std::string k = (kind.isEmpty() ? pageKind() : kind).toStdString();
    const std::string p = (pattern.isEmpty() ? pagePattern() : pattern).toStdString();
    m_engine->set_page_style(k, landscape, p);
    afterEdit();
}

void InkCanvas::setPressureResponse(int response)
{
    response = qBound(0, response, 3);
    if (!assign(m_pressureResponse, response))
        return;
    constexpr double gammas[] = {0.6, 1.0, 1.6, 1.0};
    m_engine->set_pressure_ignored(response == 3);
    m_engine->set_pressure_gamma(gammas[response]);
    Q_EMIT inputSettingsChanged();
}

void InkCanvas::setSmoothing(int level)
{
    level = qBound(0, level, 3);
    if (!assign(m_smoothing, level))
        return;
    m_engine->set_smoothing_level(static_cast<std::uint8_t>(level));
    Q_EMIT inputSettingsChanged();
}

void InkCanvas::setDeskColor(const QColor &color)
{
    if (!assign(m_deskColor, color))
        return;
    m_engine->set_desk_color(color.redF(), color.greenF(), color.blueF());
    Q_EMIT deskColorChanged();
    repaint();
}

void InkCanvas::setDarkPages(bool on)
{
    if (!assign(m_darkPages, on))
        return;
    m_engine->set_dark_pages(on);
    Q_EMIT darkPagesChanged();
    repaint();
}

QColor InkCanvas::textColor() const
{
    return pageColor(QColor(0x1a, 0x1a, 0x1f));
}

QColor InkCanvas::pageColor(const QColor &color) const
{
    return m_darkPages ? darkPageColor(color) : color;
}

void InkCanvas::viewMoved()
{
    updateShown();
    Q_EMIT viewChanged();
    m_settleTimer.start();
    repaint();
}

bool InkCanvas::event(QEvent *event)
{
    if (event->type() == QEvent::NativeGesture) {
        const auto *gesture = static_cast<QNativeGestureEvent *>(event);
        if (gesture->gestureType() == Qt::ZoomNativeGesture) {
            zoomAround(gesture->position(), 1.0 + gesture->value());
            return true;
        }
    }
    return QQuickItem::event(event);
}

void InkCanvas::itemChange(ItemChange change, const ItemChangeData &value)
{
    // Qt Quick does not deliver tablet events to items, so the canvas reads them from its window.
    if (change == ItemSceneChange) {
        if (m_filteredWindow)
            m_filteredWindow->removeEventFilter(this);
        m_filteredWindow = value.window;
        if (m_filteredWindow)
            m_filteredWindow->installEventFilter(this);
    }
    QQuickItem::itemChange(change, value);
}

bool InkCanvas::eventFilter(QObject *watched, QEvent *event)
{
    if (watched == qApp) {
        if (event->type() == QEvent::TabletLeaveProximity) {
            setHeldTool(-1);
            m_sideButtons = Qt::NoButton;
            hidePenTip();
        }
        return false;
    }
    // The application's filter sees every object's events; the rest is about the window's.
    if (watched != m_filteredWindow)
        return QQuickItem::eventFilter(watched, event);
    switch (event->type()) {
    case QEvent::TabletPress:
    case QEvent::TabletMove:
    case QEvent::TabletRelease:
        if (watched == window()) {
            auto *tablet = static_cast<QTabletEvent *>(event);
            static const QMetaMethod reported = QMetaMethod::fromSignal(&InkCanvas::penReported);
            if (isSignalConnected(reported)) {
                const Qt::MouseButtons side = sideButtons(tablet);
                const int button = tablet->pointerType() == QPointingDevice::PointerType::Eraser ? 3
                                   : side & firstPenButton()                                     ? 1
                                   : side & secondPenButton()                                    ? 2
                                                                                                 : 0;
                Q_EMIT penReported(tablet->scenePosition(), tablet->pressure(), tablet->xTilt(),
                                   tablet->yTilt(), button, tablet->pressure() > 0);
            }
            if (otherTakesPen(tablet->scenePosition())) {
                hidePenTip();
                return false;
            }
            // Only the canvas accepting the event handles the transition.
            trackPenButtons(tablet);
#ifdef Q_OS_WIN
            if (const QEvent::Type type = penContactType(tablet); type != tablet->type()) {
                QTabletEvent fixed = penEventAs(tablet, type);
                fixed.setTimestamp(tablet->timestamp());
                tablet->accept();
                return handleTablet(&fixed);
            }
#else
            // Qt makes a side button's press or release a tablet press or release, also with
            // the tip in the air. Only the tip's (the left button) touches the page.
            if (tablet->type() != QEvent::TabletMove && tablet->button() != Qt::LeftButton) {
                QTabletEvent move = tabletMoveFrom(tablet);
                move.setTimestamp(tablet->timestamp());
                tablet->accept();
                return handleTablet(&move);
            }
#endif
            return handleTablet(tablet);
        }
        break;
    case QEvent::MouseMove:
        // Some systems move the mouse along with the pen; only a mouse on its own counts.
        if (m_cursorHidden && isMouse(static_cast<QMouseEvent *>(event))
            && m_penSeen.elapsed() > m_palmRejection)
            hideCursor(false);
        break;
    default:
        break;
    }
    return QQuickItem::eventFilter(watched, event);
}

QList<InkCanvas *> InkCanvas::windowCanvases() const
{
    QList<InkCanvas *> out = s_canvases;
    out.removeIf([this](const InkCanvas *canvas) { return canvas->window() != window(); });
    return out;
}

bool InkCanvas::otherTakesPen(QPointF scenePosition) const
{
    if (m_tabletGrab || m_tabletForward)
        return false;
    const InkCanvas *forwarder = nullptr;
    for (const InkCanvas *other : windowCanvases()) {
        if (other != this
            && (other->m_tabletGrab || other->m_tabletForward || other->ownsScenePoint(scenePosition)))
            return true;
        if (!forwarder && other->isVisible())
            forwarder = other;
    }
    // Off every page only one of them turns the pen into a mouse.
    return !ownsScenePoint(scenePosition) && forwarder && forwarder != this;
}

bool InkCanvas::ownsScenePoint(QPointF scenePosition) const
{
    if (!isVisible() || !isEnabled() || !contains(mapFromScene(scenePosition)))
        return false;
    const QQuickItem *hit = inputItemAt(window()->contentItem(), scenePosition);
    return !hit || hit == this;
}

// The topmost item that takes pointer input there; layers without input are skipped.
QQuickItem *InkCanvas::inputItemAt(QQuickItem *item, QPointF scenePosition) const
{
    if (!item->isVisible() || !item->isEnabled())
        return nullptr;
    if (item->inherits("QQuickOverlay")) {
        // It spans the window while a popup is open: only popups cover what lies beneath.
        // An open menu takes the press that closes it; the pen editor stays open to writing.
        for (const QQuickItem *child : item->childItems()) {
            if (!child->isVisible())
                continue;
            const QObject *popup = child->parent();
            if ((popup && popup->inherits("QQuickMenu"))
                || child->contains(child->mapFromScene(scenePosition)))
                return item;
        }
        return nullptr;
    }
    const bool inside = item->contains(item->mapFromScene(scenePosition));
    if (item->clip() && !inside)
        return nullptr;
    // In painting order, like Qt Quick: the canvas is declared after the layers above it, at z -1.
    QList<QQuickItem *> children = item->childItems();
    const auto byZ = [](const QQuickItem *a, const QQuickItem *b) { return a->z() < b->z(); };
    // Most lists already are: this runs on every pen move.
    if (!std::is_sorted(children.cbegin(), children.cend(), byZ))
        std::stable_sort(children.begin(), children.end(), byZ);
    for (auto it = children.crbegin(); it != children.crend(); ++it) {
        if (QQuickItem *hit = inputItemAt(*it, scenePosition))
            return hit;
    }
    if (!inside)
        return nullptr;
    if (item == this || item->acceptedMouseButtons() != Qt::NoButton || item->acceptTouchEvents())
        return item;
    // Items that only have a TapHandler or DragHandler take input too.
    for (const QObject *child : item->children()) {
        if (child->inherits("QQuickPointerHandler") && !child->inherits("QQuickHoverHandler"))
            return item;
    }
    return nullptr;
}

void InkCanvas::forwardAsMouse(QTabletEvent *event)
{
    m_mouseForwarded = true;
    QEvent::Type type = QEvent::MouseMove;
    if (event->type() == QEvent::TabletPress) {
        type = QEvent::MouseButtonPress;
        // The tip with a barrel button held is a right click.
        m_forwardButton = sideButtons(event) ? Qt::RightButton : Qt::LeftButton;
    } else if (event->type() == QEvent::TabletRelease) {
        type = QEvent::MouseButtonRelease;
    }
    const bool down = m_tabletForward && type != QEvent::MouseButtonRelease;
    // It expects native pixels like a platform sends; Qt's own are scaled on 125-200% screens.
    QWindowSystemInterface::handleMouseEvent(window(), event->timestamp(),
                                             QHighDpi::toNativeLocalPosition(event->position(), window()),
                                             QHighDpi::toNativeGlobalPosition(event->globalPosition(), window()),
                                             down ? Qt::MouseButtons(m_forwardButton) : Qt::NoButton,
                                             type == QEvent::MouseMove ? Qt::NoButton : m_forwardButton,
                                             type);
}

bool InkCanvas::handleTablet(QTabletEvent *event)
{
    event->accept();
    // Outside the page the pen is a mouse: Qt's own fallback loses taps to stylus-aware handlers.
    if (m_tabletForward || (!m_tabletGrab && !ownsScenePoint(event->scenePosition()))) {
        forwardOffPage(event);
        return true;
    }
    if (event->type() == QEvent::TabletPress)
        Q_EMIT pressed();
    for (InkCanvas *canvas : windowCanvases()) {
        canvas->m_penSeen.restart();
        canvas->m_ignoreTouch = true;
        canvas->cancelTouchStroke();
    }
    hideCursor(true);
    // Otherwise the control the pen last pointed at stays hovered, with its tooltip.
    if (m_mouseForwarded) {
        m_mouseForwarded = false;
        QWindowSystemInterface::handleLeaveEvent(window());
    }

    const QPointF position = mapFromScene(event->scenePosition());
    const PointerSample sample{position.x(),
                               position.y(),
                               event->pressure(),
                               true,
                               event->xTilt(),
                               event->yTilt(),
                               static_cast<std::uint32_t>(event->timestamp())};
    const Tool penTool = this->penTool(event);
    m_tipEraser = penTool == Eraser;
    if (event->type() == QEvent::TabletPress)
        tabletPress(position, sample, penTool, event->pointerType() == QPointingDevice::PointerType::Eraser);
    else if (event->type() == QEvent::TabletMove)
        tabletMove(position, sample);
    else
        tabletRelease(position, sample);
    repaint();
    return true;
}

void InkCanvas::forwardOffPage(QTabletEvent *event)
{
    hidePenTip();
    hideCursor(false);
    if (event->type() == QEvent::TabletPress)
        m_tabletForward = true;
    forwardAsMouse(event);
    // One event behind, since the forwarded mouse event is queued.
    setPenCursor(window(), window()->cursor());
    if (event->type() == QEvent::TabletRelease)
        m_tabletForward = false;
}

void InkCanvas::tabletPress(QPointF position, const PointerSample &sample, Tool penTool, bool eraserEnd)
{
    m_tabletGrab = true;
    if (requestBox(penTool, position))
        return;
    // Drawing ends typing in a text box.
    forceActiveFocus();
    beginTap(position, penTool);
    if (penTool == SelectText) {
        m_tabletPanning = !beginTextSelection(position);
        m_lastPanPosition = position;
        return;
    }
    m_tabletPanning = !m_engine->pointer_down(eraserEnd ? 1 : 0, sample, engineTool(penTool));
    m_lastPanPosition = position;
    if (!m_tabletPanning)
        trackHold(position);
    hidePenTip();
}

void InkCanvas::continueStroke(const PointerSample &sample)
{
    m_engine->pointer_move(rust::Slice<const PointerSample>(&sample, 1));
    trackHold({sample.x, sample.y});
    updateSelection();
    if (m_engine->has_selection_drag())
        refreshTexts();
}

void InkCanvas::finishStroke()
{
    m_holdTimer.stop();
    m_engine->pointer_up();
    if (m_engine->laser_shown()) {
        // Starting it while it runs would do nothing.
        m_laserFade.stop();
        m_laserFade.start();
    }
    afterEdit();
}

void InkCanvas::panTo(QPointF position, QPointF &last)
{
    const QPointF delta = position - last;
    last = position;
    m_followReplay = false;
    m_engine->pan_by(delta.x(), delta.y());
    viewMoved();
}

bool InkCanvas::requestBox(Tool tool, QPointF p)
{
    if (tool != Text && tool != Math)
        return false;
    const auto id = static_cast<qint64>(tool == Text ? m_engine->text_at(p.x(), p.y()) : m_engine->math_at(p.x(), p.y()));
    if (id == 0)
        m_engine->begin_typing();
    if (tool == Text)
        Q_EMIT textRequested(p, id);
    else
        Q_EMIT mathRequested(p, id);
    return true;
}

void InkCanvas::tabletMove(QPointF position, const PointerSample &sample)
{
    if (m_tabletPanning) {
        panTo(position, m_lastPanPosition);
    } else if (m_selectingText) {
        moveTextSelection(position);
    } else if (m_engine->is_drawing()) {
        continueStroke(sample);
    } else {
        showPenTip(position);
    }
}

void InkCanvas::tabletRelease(QPointF position, const PointerSample &sample)
{
    m_tabletGrab = false;
    m_tabletPanning = false;
    m_holdTimer.stop();
    if (m_selectingText)
        endTextSelection();
    if (m_engine->is_drawing()) {
        m_engine->pointer_move(rust::Slice<const PointerSample>(&sample, 1));
        finishStroke();
    }
    endTap(position);
    showPenTip(position);
}

void InkCanvas::beginTap(QPointF position, Tool tool)
{
    m_handTap = tool == Hand;
    m_linkTap = tool == Hand || tool == SelectText;
    m_tapStart = position;
    m_tapTime.start();
}

/// Follows a link of the PDF.
bool InkCanvas::tapLink(QPointF position)
{
    if (!m_engine->pdf_link_at(position.x(), position.y()))
        return false;
    const QString url = toQ(m_engine->follow_pdf_link(position.x(), position.y()));
    if (url.isEmpty())
        viewMoved();
    else
        Q_EMIT webLinkTapped(url);
    return true;
}

bool InkCanvas::tapMoment(QPointF position)
{
    if (!m_replaying)
        return false;
    const WrittenAt at = m_engine->moment_at(position.x(), position.y());
    if (at.recording != 0)
        Q_EMIT momentTapped(at.recording, at.ms);
    return at.recording != 0;
}

void InkCanvas::endTap(QPointF position)
{
    const bool tap = m_tapTime.elapsed() < kTapTime && QLineF(position, m_tapStart).length() < kTapSlop / 2;
    const bool hand = std::exchange(m_handTap, false);
    const bool link = std::exchange(m_linkTap, false);
    if (!tap || (hand && tapMoment(position)))
        return;
    const auto id = static_cast<qint64>(m_engine->text_at(position.x(), position.y()));
    if (id != 0) {
        if (hand)
            Q_EMIT textTapped(position, id);
    } else if (link) {
        tapLink(position);
    }
}

void InkCanvas::mousePressEvent(QMouseEvent *event)
{
    if (!isMouse(event)) {
        event->ignore();
        return;
    }
    Q_EMIT pressed();
    hidePenTip();
    const QPointF position = event->position();
    if (event->button() == Qt::MiddleButton) {
        m_mousePanning = true;
    } else if (event->button() == Qt::LeftButton && !requestBox(tool(), position)) {
        forceActiveFocus();
        beginTap(position, tool());
        if (tool() == SelectText) {
            m_mousePanning = !beginTextSelection(position);
        } else {
            m_mousePanning = !m_engine->pointer_down(2, sampleAt(position, event->timestamp()), 255);
            if (!m_mousePanning)
                trackHold(position);
        }
    }
    if (m_mousePanning) {
        m_panButton = event->button();
        m_lastPanPosition = position;
    }
    event->accept();
    repaint();
}

void InkCanvas::mouseMoveEvent(QMouseEvent *event)
{
    if (m_mousePanning) {
        panTo(event->position(), m_lastPanPosition);
    } else if (m_selectingText) {
        moveTextSelection(event->position());
    } else if (m_engine->is_drawing()) {
        continueStroke(sampleAt(event->position(), event->timestamp()));
        repaint();
    }
}

void InkCanvas::mouseReleaseEvent(QMouseEvent *event)
{
    if (m_mousePanning && event->button() == m_panButton) {
        m_mousePanning = false;
        if (event->button() == Qt::LeftButton)
            endTap(event->position());
    } else if (m_selectingText) {
        endTextSelection();
        endTap(event->position());
    } else if (m_engine->is_drawing()) {
        finishStroke();
        endTap(event->position());
    }
}

void InkCanvas::hoverMoveEvent(QHoverEvent *event)
{
    if (isMouse(event) && (!m_penSeen.isValid() || m_penSeen.elapsed() > m_palmRejection))
        hidePenTip();
    const bool reads = tool() == Hand || tool() == SelectText;
    if (assign(m_overLink, reads && m_engine->pdf_link_at(event->position().x(), event->position().y())))
        showCursor();
}

void InkCanvas::hoverLeaveEvent(QHoverEvent *)
{
    hidePenTip();
}

void InkCanvas::touchEvent(QTouchEvent *event)
{
    event->accept();
    // Reject the whole contact, even if a resting palm outlasts the delay.
    if (event->type() == QEvent::TouchBegin)
        m_ignoreTouch = m_touchMode == 2 || (m_penSeen.isValid() && m_penSeen.elapsed() < m_palmRejection);
    if (m_ignoreTouch || event->type() == QEvent::TouchCancel) {
        cancelTouchStroke();
        repaint();
        return;
    }

    if (event->type() == QEvent::TouchBegin)
        Q_EMIT pressed();
    QList<QEventPoint> active;
    for (const QEventPoint &point : event->points()) {
        if (point.state() != QEventPoint::Released)
            active.append(point);
    }
    if (active.size() >= 2)
        pinch(active[0].position(), active[1].position());
    else if (active.size() == 1)
        moveOneFinger(active.first());
    else
        endTouch();
    repaint();
}

void InkCanvas::cancelTouchStroke()
{
    if (m_touchDrawing) {
        m_holdTimer.stop();
        m_engine->pointer_cancel();
        repaint();
    }
    m_tapCandidate = false;
    m_pinching = false;
    m_touchDrawing = false;
}

void InkCanvas::pinch(QPointF a, QPointF b)
{
    m_tapCandidate = false;
    // A second finger turns an accidental finger stroke into navigation.
    if (m_touchDrawing)
        cancelTouchStroke();
    const QPointF center = (a + b) / 2;
    const qreal distance = qMax<qreal>(QLineF(a, b).length(), 1);
    if (!m_pinching) {
        m_pinching = true;
        m_pinchStartZoom = m_engine->zoom();
        m_pinchStartOffset = QPointF(m_engine->offset_x(), m_engine->offset_y());
        m_pinchStartCenter = center;
        m_pinchStartDistance = distance;
        m_lastTouchPosition = center;
        return;
    }
    const qreal zoom = qBound(kMinZoom, m_pinchStartZoom * distance / m_pinchStartDistance, kMaxZoom);
    // Two fingers that only scroll never keep their distance to the pixel: a fitted page stays so.
    if (m_engine->fit() != 0 && qAbs(distance / m_pinchStartDistance - 1) < 0.05) {
        panTo(center, m_lastTouchPosition);
        return;
    }
    m_engine->set_fit(0);
    m_followReplay = false;
    const QPointF anchor = (m_pinchStartCenter - m_pinchStartOffset) / m_pinchStartZoom;
    const QPointF offset = center - anchor * zoom;
    m_engine->set_view(zoom, offset.x(), offset.y());
    viewMoved();
}

void InkCanvas::moveOneFinger(const QEventPoint &point)
{
    if (m_pinching) {
        // Back to one finger: continue as a pan from here.
        m_pinching = false;
        m_lastTouchPosition = point.position();
    } else if (point.state() == QEventPoint::Pressed) {
        m_touchDrawing = m_itemTool < 0
            && m_engine->pointer_down(3, sampleAt(point.position(), point.timestamp()), 255);
        if (m_touchDrawing)
            trackHold(point.position());
        m_lastTouchPosition = point.position();
        m_tapCandidate = !m_touchDrawing;
        m_tapStart = point.position();
        m_tapTime.start();
    } else if (m_touchDrawing) {
        continueStroke(sampleAt(point.position(), point.timestamp()));
    } else {
        if (QLineF(point.position(), m_tapStart).length() > kTapSlop)
            m_tapCandidate = false;
        if (m_touchMode == 0)
            panTo(point.position(), m_lastTouchPosition);
        else
            m_lastTouchPosition = point.position();
    }
}

void InkCanvas::endTouch()
{
    if (m_touchDrawing) {
        finishStroke();
    }
    const bool tap = m_tapCandidate && !m_pinching && m_tapTime.elapsed() < kTapTime;
    m_tapCandidate = false;
    m_touchDrawing = false;
    m_pinching = false;
    if (!tap)
        return;
    const QPointF p = m_tapStart;
    if (requestBox(tool(), p) || tapMoment(p))
        return;
    const auto id = static_cast<qint64>(m_engine->text_at(p.x(), p.y()));
    // A finger that only scrolls follows links with any tool.
    if (id == 0 && tapLink(p))
        return;
    if (tool() == SelectText) {
        // Its handles take in more than the word.
        m_engine->select_word(p.x(), p.y());
        updateTextSelection();
        repaint();
    } else if (id != 0 && (tool() == Hand || m_replaying)) {
        Q_EMIT textTapped(p, id);
    }
}

void InkCanvas::wheelEvent(QWheelEvent *event)
{
    m_followReplay = false;
    const QPoint pixels = event->pixelDelta();
    const QPoint degrees = event->angleDelta();
    if (event->modifiers() & Qt::ControlModifier) {
        const double notches = !degrees.isNull() ? degrees.y() / 120.0 : pixels.y() / 100.0;
        const QPointF p = event->position();
        m_engine->zoom_around(p.x(), p.y(), m_engine->zoom() * std::pow(kWheelZoomStep, notches));
    } else if (!pixels.isNull()) {
        m_engine->pan_by(pixels.x(), pixels.y());
    } else {
        m_engine->pan_by(degrees.x() / 120.0 * kWheelScrollStep,
                         degrees.y() / 120.0 * kWheelScrollStep);
    }
    event->accept();
    viewMoved();
}

void InkCanvas::setHoldDelay(int ms)
{
    ms = qBound(200, ms, 2000);
    if (!assign(m_holdDelay, ms))
        return;
    m_holdTimer.setInterval(ms);
    Q_EMIT inputSettingsChanged();
}

void InkCanvas::setPenButtonTool(int which, int tool)
{
    tool = tool >= Pen && tool <= Laser ? tool : -1;
    if (tool == m_penButtonTools[which])
        return;
    m_penButtonTools[which] = tool;
    Q_EMIT inputSettingsChanged();
}

void InkCanvas::setPenButtonsSwitch(bool on)
{
    if (!assign(m_penButtonsSwitch, on))
        return;
    m_toolBeforeSwitch = -1;
    Q_EMIT inputSettingsChanged();
}

int InkCanvas::heldPenButton(const QTabletEvent *event) const
{
    if (event->pointerType() == QPointingDevice::PointerType::Eraser)
        return 2;
    // Switching, the side buttons change the tool itself.
    if (m_penButtonsSwitch)
        return -1;
    const Qt::MouseButtons side = sideButtons(event);
    if (side & firstPenButton())
        return 0;
    if (side & secondPenButton())
        return 1;
    return -1;
}

bool InkCanvas::hasSecondPenButton() const
{
#ifdef Q_OS_WIN
    return !nativePen();
#else
    return true;
#endif
}

InkCanvas::Tool InkCanvas::penTool(const QTabletEvent *event) const
{
    const int which = heldPenButton(event);
    const int choice = which < 0 ? -1 : m_penButtonTools[which];
    return choice < 0 ? tool() : static_cast<Tool>(choice);
}

void InkCanvas::trackPenButtons(const QTabletEvent *event)
{
    const int which = heldPenButton(event);
    const Qt::MouseButtons side = event->pointerType() == QPointingDevice::PointerType::Eraser
        ? Qt::MouseButtons()
        : sideButtons(event);
    const Qt::MouseButtons clicked = side & ~m_sideButtons;
    for (InkCanvas *canvas : windowCanvases()) {
        canvas->setHeldTool(which < 0 ? -1 : m_penButtonTools[which]);
        canvas->m_sideButtons = side;
    }
    if (!m_penButtonsSwitch || !clicked || m_tabletGrab)
        return;
    const int tool = m_penButtonTools[clicked & firstPenButton() ? 0 : 1];
    if (tool >= 0)
        switchToPenButtonTool(tool);
}

void InkCanvas::setHeldTool(int tool)
{
    if (!assign(m_heldTool, tool))
        return;
    Q_EMIT shownToolChanged();
}

// A click switches to the button's tool, and on that tool back to the one before.
void InkCanvas::switchToPenButtonTool(int tool)
{
    const bool back = this->tool() == tool && m_toolBeforeSwitch >= 0;
    const Tool next = static_cast<Tool>(back ? m_toolBeforeSwitch : tool);
    const int before = back ? -1 : m_toolBeforeSwitch >= 0 ? m_toolBeforeSwitch : this->tool();
    if (next == this->tool())
        return;
    // The other half of a split view follows the tool, so it remembers the way back as well.
    for (InkCanvas *canvas : windowCanvases()) {
        canvas->m_switchingTool = true;
        canvas->setTool(next);
        canvas->m_switchingTool = false;
        canvas->m_toolBeforeSwitch = before;
    }
}

void InkCanvas::setPalmRejection(int ms)
{
    ms = qBound(0, ms, 3000);
    if (!assign(m_palmRejection, ms))
        return;
    Q_EMIT inputSettingsChanged();
}

void InkCanvas::setTouchMode(int mode)
{
    mode = qBound(0, mode, 2);
    if (!assign(m_touchMode, mode))
        return;
    if (mode == 2)
        cancelTouchStroke();
    Q_EMIT inputSettingsChanged();
}

void InkCanvas::setPenTipVisible(bool on)
{
    if (!assign(m_penTipVisible, on))
        return;
    if (!on)
        hidePenTip();
    Q_EMIT inputSettingsChanged();
}

void InkCanvas::setPenTipSize(qreal radius)
{
    radius = qBound(1.0, radius, 8.0);
    if (qFuzzyCompare(radius, m_penTipSize))
        return;
    m_penTipSize = radius;
    repaint();
    Q_EMIT inputSettingsChanged();
}

void InkCanvas::showPenTip(QPointF position)
{
    if (!m_penTipVisible)
        return;
    m_tipPosition = position;
    m_tipVisible = true;
    repaint();
}

void InkCanvas::hideCursor(bool hide)
{
    // Item cursors only follow mouse events, which a pen on the page doesn't send.
    if (!assign(m_cursorHidden, hide))
        return;
    if (hide)
        QGuiApplication::setOverrideCursor(Qt::BlankCursor);
    else
        QGuiApplication::restoreOverrideCursor();
    if (hide && window())
        setPenCursor(window(), QCursor(Qt::BlankCursor));
}

void InkCanvas::hidePenTip()
{
    if (m_tipVisible) {
        m_tipVisible = false;
        repaint();
    }
}

void InkCanvas::geometryChange(const QRectF &newGeometry, const QRectF &oldGeometry)
{
    QQuickItem::geometryChange(newGeometry, oldGeometry);
    const qreal oldWidth = oldGeometry.width();
    const qreal newWidth = newGeometry.width();
    if (window() && m_engine->fit() != 0 && newWidth > 0 && newGeometry.height() > 0) {
        m_engine->set_viewport(newWidth, newGeometry.height(), window()->effectiveDevicePixelRatio());
        viewMoved();
    } else if (window() && oldWidth <= 0 && newWidth > 0) {
        // A page loaded while hidden (the other half of a split) is laid out for its real size.
        m_engine->set_viewport(newWidth, newGeometry.height(), window()->effectiveDevicePixelRatio());
        m_engine->reset_view();
        viewMoved();
    } else if (oldWidth > 0 && newWidth > 0 && !qFuzzyCompare(oldWidth, newWidth)
               && pageKind() != "endless"_L1) {
        // Paper and PDFs stay centred when the canvas narrows or widens, e.g. beside another page.
        m_engine->pan_by((newWidth - oldWidth) / 2, 0);
        viewMoved();
    }
    repaint();
}

QSGNode *InkCanvas::updatePaintNode(QSGNode *oldNode, UpdatePaintNodeData *)
{
    return paintLayer(oldNode, 0, m_pageNodes);
}

namespace {
/// The dot that follows the pen, or for the eraser a ring as large as what it removes.
QImage penTipImage(qreal radius, qreal dpr, bool eraser, const QColor &color)
{
    const int px = qCeil(radius * 2 * dpr) + 2;
    QImage dot(px, px, QImage::Format_ARGB32_Premultiplied);
    dot.fill(Qt::transparent);
    QPainter painter(&dot);
    painter.setRenderHint(QPainter::Antialiasing);
    if (eraser) {
        const QRectF ring(1.5 * dpr, 1.5 * dpr, px - 3 * dpr, px - 3 * dpr);
        painter.setPen(QPen(QColor(255, 255, 255, 220), 3 * dpr));
        painter.drawEllipse(ring);
        painter.setPen(QPen(QColor(60, 60, 70, 230), 1.2 * dpr));
        painter.drawEllipse(ring);
    } else {
        painter.setPen(QPen(QColor(255, 255, 255, 200), 1));
        painter.setBrush(color);
        painter.drawEllipse(QRectF(1, 1, px - 2, px - 2));
    }
    return dot;
}
}

QSGNode *InkCanvas::paintLayer(QSGNode *oldNode, int layer, LayerNodes &nodes)
{
    QQuickWindow *win = window();
    if (!win)
        return oldNode;
    QSGNode *root = oldNode;
    if (!root) {
        // Layers are transform nodes: the software renderer only passes transform and clip to later-added children of stateful nodes.
        root = new QSGNode;
        nodes.tileRoot = new QSGTransformNode;
        root->appendChildNode(nodes.tileRoot);
        if (layer == OverlayLayer) {
            nodes.tipRoot = new QSGTransformNode;
            root->appendChildNode(nodes.tipRoot);
        }
        nodes.tiles.clear();
        nodes.tip = nullptr;
    }
    updateTiles(win, layer, nodes);
    if (layer == OverlayLayer)
        updatePenTip(win, nodes);
    return root;
}

void InkCanvas::updateTiles(QQuickWindow *win, int layer, LayerNodes &nodes)
{
    m_engine->set_viewport(width(), height(), win->effectiveDevicePixelRatio());
    const rust::Vec<TileInfo> tiles = m_engine->frame(static_cast<std::uint8_t>(layer));
    const int size = static_cast<int>(m_engine->tile_size());

    // Only changed tiles are replaced, so renderers keep their batches.
    QHash<quint64, TileNode> visible;
    visible.reserve(static_cast<qsizetype>(tiles.size()));
    for (const TileInfo &tile : tiles) {
        const quint64 key = tileKey(tile);
        QSGNode *parent = nodes.tileRoot;
        TileNode entry = nodes.tiles.take(key);
        if (!entry.node || entry.generation != tile.generation) {
            const rust::Slice<const std::uint8_t> pixels =
                m_engine->tile_pixels(tile.layer, tile.x, tile.y);
            // A tile the engine no longer has keeps its old picture rather than reading past the end.
            if (pixels.size() < std::size_t(size) * std::size_t(size) * 4) {
                if (entry.node)
                    visible.insert(key, entry);
                continue;
            }
            const QImage image(pixels.data(), size, size, size * 4,
                               QImage::Format_RGBA8888_Premultiplied);
            // Deep copy: the engine may redraw this buffer before the upload happens.
            QSGTexture *texture = win->createTextureFromImage(
                image.copy(), layer == 0 ? QQuickWindow::CreateTextureOptions()
                                         : QQuickWindow::TextureHasAlphaChannel);
            QSGImageNode *node = win->createImageNode();
            node->setTexture(texture);
            node->setOwnsTexture(true);
            node->setFiltering(QSGTexture::Linear);
            // Nodes own their texture, so deleting the old node frees its pixels.
            if (entry.node) {
                parent->insertChildNodeBefore(node, entry.node);
                parent->removeChildNode(entry.node);
                delete entry.node;
            } else {
                parent->appendChildNode(node);
            }
            entry.node = node;
            entry.generation = tile.generation;
        }
        const QRectF rect(tile.rect_x, tile.rect_y, tile.rect_w, tile.rect_h);
        if (entry.node->rect() != rect)
            entry.node->setRect(rect);
        visible.insert(key, entry);
    }
    for (const TileNode &stale : std::as_const(nodes.tiles)) {
        stale.node->parent()->removeChildNode(stale.node);
        delete stale.node;
    }
    nodes.tiles = std::move(visible);
}

void InkCanvas::updatePenTip(QQuickWindow *win, LayerNodes &nodes)
{
    const qreal tipRadius = m_tipEraser ? m_eraserSize : m_penTipSize;
    const QColor color = tool() == Laser ? LaserRed : pageColor(m_penColor);
    if (nodes.tip && (!m_tipVisible || m_tipColor != color || m_tipBuiltEraser != m_tipEraser
                      || m_tipBuiltRadius != tipRadius)) {
        nodes.tipRoot->removeChildNode(nodes.tip);
        delete nodes.tip;
        nodes.tip = nullptr;
    }
    if (m_tipVisible) {
        if (!nodes.tip) {
            const QImage dot = penTipImage(tipRadius, win->effectiveDevicePixelRatio(), m_tipEraser, color);
            nodes.tip = win->createImageNode();
            nodes.tip->setTexture(win->createTextureFromImage(dot, QQuickWindow::TextureHasAlphaChannel));
            nodes.tip->setOwnsTexture(true);
            m_tipColor = color;
            m_tipBuiltEraser = m_tipEraser;
            m_tipBuiltRadius = tipRadius;
            nodes.tipRoot->appendChildNode(nodes.tip);
        }
        const qreal r = tipRadius + 1;
        nodes.tip->setRect(QRectF(m_tipPosition.x() - r, m_tipPosition.y() - r, 2 * r, 2 * r));
    }
}

void InkCanvas::releaseResources()
{
    // The scene graph deletes the node tree.
    m_pageNodes = {};
}

InkLayer::InkLayer(QQuickItem *parent)
    : QQuickItem(parent)
{
    setFlag(ItemHasContents, true);
}

void InkLayer::setCanvas(InkCanvas *canvas)
{
    if (m_canvas == canvas)
        return;
    disconnect(m_repaint);
    m_canvas = canvas;
    if (m_canvas)
        m_repaint = connect(m_canvas, &InkCanvas::repainted, this, &QQuickItem::update);
    m_rebuild = true;
    Q_EMIT canvasChanged();
    update();
}

void InkLayer::setSheet(int layer)
{
    if (m_layer == layer)
        return;
    m_layer = layer;
    m_rebuild = true;
    Q_EMIT sheetChanged();
    update();
}

QSGNode *InkLayer::updatePaintNode(QSGNode *oldNode, UpdatePaintNodeData *)
{
    // A node tree built for another canvas or layer starts over.
    if (m_rebuild || !m_canvas) {
        m_rebuild = false;
        delete oldNode;
        oldNode = nullptr;
        m_nodes = {};
    }
    if (!m_canvas)
        return nullptr;
    return m_canvas->paintLayer(oldNode, m_layer, m_nodes);
}

void InkLayer::releaseResources()
{
    m_nodes = {};
}
