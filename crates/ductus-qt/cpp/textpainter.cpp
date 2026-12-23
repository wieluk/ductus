#include "ductus-qt/cpp/textpainter.h"
#include "ductus-qt/cpp/rustconv.h"
#include "ductus-qt/cpp/textmarks.h"
#include "ductus-qt/src/ffi.cxxqt.h"

#include <QFont>
#include <QGuiApplication>
#include <QPainter>
#include <QTextBlock>
#include <QTextCursor>
#include <QTextDocument>
#include <QTransform>
#include <QUrl>

namespace {
/// The same font the text boxes use on screen; 16 px is 12 pt.
QFont textFont()
{
    QFont font = QGuiApplication::font();
    font.setPixelSize(16);
    return font;
}

/// Markdown from a page may name any picture on this computer: an export never pulls one in.
class InertDocument : public QTextDocument
{
protected:
    QVariant loadResource(int, const QUrl &) override { return {}; }
};

/// Qt opens a picture's file itself when loadResource has nothing, so they must go.
void removePictures(QTextDocument &doc)
{
    QTextCursor cursor(&doc);
    while (!(cursor = doc.find(QString(QChar::ObjectReplacementCharacter), cursor)).isNull())
        cursor.removeSelectedText();
}

/// Links and colours as the page shows them: the app's own link colour may be light, for its dark look.
void restyle(QTextDocument &doc, bool darkPage)
{
    struct Part { int from, to; QTextCharFormat shown; };
    QList<Part> parts;
    for (QTextBlock block = doc.begin(); block.isValid(); block = block.next())
        for (auto it = block.begin(); !it.atEnd(); ++it) {
            const QTextFragment f = it.fragment();
            if (const QTextCharFormat shown = shownFormat(f.charFormat(), darkPage); !shown.isEmpty())
                parts << Part{f.position(), f.position() + f.length(), shown};
        }
    QTextCursor cursor(&doc);
    for (const Part &part : parts) {
        cursor.setPosition(part.from);
        cursor.setPosition(part.to, QTextCursor::KeepAnchor);
        cursor.mergeCharFormat(part.shown);
    }
}

QTransform turn(const TextRow &text)
{
    const QPointF center(text.x + text.width / 2, text.y + text.height / 2);
    return QTransform().translate(center.x(), center.y()).rotate(text.angle).translate(-center.x(), -center.y());
}
}

QRectF textBounds(const TextRow &text)
{
    const QRectF box(text.x, text.y, text.width, text.height);
    return turn(text).mapRect(box);
}

void paintTextBox(QPainter &painter, const TextRow &text, bool darkPage)
{
    InertDocument doc;
    doc.setDefaultFont(textFont());
    doc.setDocumentMargin(0);
    // With its HTML, as on screen: underline, colour and size are kept in tags.
    doc.setMarkdown(toQ(text.markdown), QTextDocument::MarkdownDialectGitHub);
    removePictures(doc);
    restyle(doc, darkPage);
    doc.setTextWidth(text.width / text.scale);
    painter.save();
    painter.setTransform(turn(text), true);
    painter.translate(text.x, text.y);
    painter.scale(text.scale, text.scale);
    doc.drawContents(&painter);
    painter.restore();
}
