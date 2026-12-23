#include "ductus-qt/cpp/sheetthumbnail.h"
#include "ductus-qt/cpp/textpainter.h"
#include "ductus-qt/src/ffi.cxxqt.h"

#include <QPainter>
#include <QQuickWindow>

#include <functional>

namespace {
struct Queue
{
    QList<QPointer<SheetThumbnail>> items;
    QTimer timer;
};

Queue &queue()
{
    // Never destroyed: timers may not outlive the application.
    static auto *queue = new Queue;
    return *queue;
}
}

SheetThumbnail::SheetThumbnail(QQuickItem *parent)
    : QQuickPaintedItem(parent)
{
    m_edited.setSingleShot(true);
    m_edited.setInterval(700);
    connect(&m_edited, &QTimer::timeout, this, &SheetThumbnail::enqueue);
}

void SheetThumbnail::setCanvas(InkCanvas *canvas)
{
    if (canvas == m_canvas)
        return;
    if (m_canvas)
        disconnect(m_canvas, nullptr, this, nullptr);
    m_canvas = canvas;
    m_image = {};
    if (m_canvas) {
        connect(m_canvas, &InkCanvas::edited, this, [this] { m_edited.start(); });
        connect(m_canvas, &InkCanvas::darkPagesChanged, this, &SheetThumbnail::enqueue);
        // Another page, or other paper.
        connect(m_canvas, &InkCanvas::pageStyleChanged, this, [this] {
            updateAspect();
            if (m_canvas->documentGeneration() != m_generation)
                enqueue();
            else
                m_edited.start();
        });
    }
    updateAspect();
    enqueue();
    Q_EMIT canvasChanged();
}

void SheetThumbnail::setSheet(int sheet)
{
    if (sheet == m_sheet)
        return;
    m_sheet = sheet;
    m_image = {};
    updateAspect();
    enqueue();
    update();
    Q_EMIT sheetChanged();
}

void SheetThumbnail::updateAspect()
{
    if (!m_canvas || m_sheet < 0)
        return;
    const rust::Vec<double> r = m_canvas->engine().sheet_rect(static_cast<std::size_t>(m_sheet));
    if (r.size() != 4 || r[2] <= 0)
        return;
    const qreal aspect = r[3] / r[2];
    if (qFuzzyCompare(aspect, m_aspect))
        return;
    m_aspect = aspect;
    Q_EMIT aspectChanged();
}

void SheetThumbnail::geometryChange(const QRectF &newGeometry, const QRectF &oldGeometry)
{
    QQuickPaintedItem::geometryChange(newGeometry, oldGeometry);
    if (!qFuzzyCompare(newGeometry.width(), oldGeometry.width()))
        enqueue();
}

void SheetThumbnail::itemChange(ItemChange change, const ItemChangeData &value)
{
    if (change == ItemVisibleHasChanged && value.boolValue)
        enqueue();
    QQuickPaintedItem::itemChange(change, value);
}

void SheetThumbnail::enqueue()
{
    Queue &q = queue();
    if (q.items.contains(this))
        return;
    q.items << this;
    if (q.timer.isActive())
        return;
    static const bool connected = [&q] {
        QObject::connect(&q.timer, &QTimer::timeout, &q.timer, [&q] {
            while (!q.items.isEmpty() && !q.items.first())
                q.items.removeFirst();
            if (q.items.isEmpty()) {
                q.timer.stop();
                return;
            }
            SheetThumbnail *next = q.items.first();
            if (next->m_canvas && next->m_canvas->engine().is_drawing())
                return;
            q.items.removeFirst();
            next->render();
        });
        return true;
    }();
    Q_UNUSED(connected);
    q.timer.start(15);
}

void SheetThumbnail::render()
{
    if (!m_canvas || !isVisible() || !window() || width() < 1 || m_sheet < 0)
        return;
    const CanvasEngine &engine = m_canvas->engine();
    const auto index = static_cast<std::size_t>(m_sheet);
    const qreal dpr = window()->effectiveDevicePixelRatio();
    const int pixels = qRound(width() * dpr);
    const quint64 state = engine.sheet_state(index);
    if (!m_image.isNull() && m_image.width() == pixels && state == m_state
        && m_canvas->documentGeneration() == m_generation)
        return;
    const SheetPicture picture = engine.sheet_picture(index, static_cast<std::uint32_t>(pixels));
    if (picture.width == 0)
        return;
    const QImage image(picture.pixels.data(), int(picture.width), int(picture.height),
                       int(picture.width) * 4, QImage::Format_RGBA8888_Premultiplied);
    m_image = image.copy();
    const rust::Vec<double> r = engine.sheet_rect(index);
    const QRectF sheet(r[0], r[1], r[2], r[3]);
    QPainter painter(&m_image);
    painter.setRenderHint(QPainter::Antialiasing);
    painter.scale(m_image.width() / sheet.width(), m_image.width() / sheet.width());
    painter.translate(-sheet.topLeft());
    painter.setPen(m_canvas->textColor());
    for (const TextRow &text : engine.texts_of_page())
        if (QRectF(text.x, text.y, text.width, text.height).intersects(sheet))
            paintTextBox(painter, text, m_canvas->darkPages());
    m_state = state;
    m_generation = m_canvas->documentGeneration();
    update();
}

void SheetThumbnail::paint(QPainter *painter)
{
    if (m_image.isNull())
        painter->fillRect(boundingRect(), Qt::white);
    else
        painter->drawImage(boundingRect(), m_image);
}
