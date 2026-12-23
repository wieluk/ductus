// Include guards: the build reaches headers through two include paths.
#ifndef DUCTUS_TEXTPAINTER_H
#define DUCTUS_TEXTPAINTER_H

#include <QRectF>

class QPainter;
struct TextRow;

/// The box as it lies turned.
QRectF textBounds(const TextRow &text);
/// Draws a text box at its place, in document units, for exports, prints and thumbnails.
void paintTextBox(QPainter &painter, const TextRow &text, bool darkPage = false);

#endif
