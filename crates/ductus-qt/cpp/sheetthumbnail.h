// Include guards: the build reaches headers through two include paths.
#ifndef DUCTUS_SHEETTHUMBNAIL_H
#define DUCTUS_SHEETTHUMBNAIL_H

#include "ductus-qt/cpp/inkcanvas.h"

#include <QImage>
#include <QPointer>
#include <QQuickPaintedItem>
#include <QTimer>

/// One sheet of the canvas's page, drawn small. It follows the page a moment after an edit.
class SheetThumbnail : public QQuickPaintedItem
{
    Q_OBJECT
    QML_ELEMENT
    Q_PROPERTY(InkCanvas *canvas READ canvas WRITE setCanvas NOTIFY canvasChanged)
    Q_PROPERTY(int sheet READ sheet WRITE setSheet NOTIFY sheetChanged)
    /// Height over width.
    Q_PROPERTY(qreal aspect READ aspect NOTIFY aspectChanged)

public:
    explicit SheetThumbnail(QQuickItem *parent = nullptr);
    InkCanvas *canvas() const { return m_canvas; }
    void setCanvas(InkCanvas *canvas);
    int sheet() const { return m_sheet; }
    void setSheet(int sheet);
    qreal aspect() const { return m_aspect; }
    void paint(QPainter *painter) override;
    /// Draws the first queued picture.
    static void drawNext();

Q_SIGNALS:
    void canvasChanged();
    void sheetChanged();
    void aspectChanged();

protected:
    void geometryChange(const QRectF &newGeometry, const QRectF &oldGeometry) override;
    void itemChange(ItemChange change, const ItemChangeData &value) override;

private:
    void updateAspect();
    /// Queues the picture; one is drawn per turn of the event loop, none while the pen writes.
    void enqueue();
    void render();

    QPointer<InkCanvas> m_canvas;
    int m_sheet = 0;
    qreal m_aspect = 1.414;
    QImage m_image;
    QTimer m_edited;
    /// What the picture shows.
    quint64 m_state = 0;
    quint64 m_generation = 0;
};

#endif
