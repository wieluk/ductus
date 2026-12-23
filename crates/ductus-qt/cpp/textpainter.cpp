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

/// In the colour links have on paper: the app's own may be light, for its dark look.
void markLinks(QTextDocument &doc)
{
    QTextCursor cursor(&doc);
    QList<std::pair<int, int>> links;
    for (QTextBlock block = doc.begin(); block.isValid(); block = block.next())
        for (auto it = block.begin(); !it.atEnd(); ++it)
            if (const QTextFragment f = it.fragment(); f.charFormat().isAnchor())
                links << std::pair{f.position(), f.position() + f.length()};
    QTextCharFormat shown;
    shown.setForeground(linkColor(false));
    shown.setFontUnderline(true);
    for (const auto &[from, to] : links) {
        cursor.setPosition(from);
        cursor.setPosition(to, QTextCursor::KeepAnchor);
        cursor.mergeCharFormat(shown);
    }
}

void darkenColors(QTextDocument &doc)
{
    struct Part { int from, to; QColor color; };
    QList<Part> parts;
    for (QTextBlock block = doc.begin(); block.isValid(); block = block.next())
        for (auto it = block.begin(); !it.atEnd(); ++it) {
            const QTextFragment f = it.fragment();
            if (f.charFormat().hasProperty(QTextFormat::ForegroundBrush))
                parts << Part{f.position(), f.position() + f.length(), f.charFormat().foreground().color()};
        }
    QTextCursor cursor(&doc);
    for (const Part &part : parts) {
        QTextCharFormat shown;
        shown.setForeground(darkPageColor(part.color));
        cursor.setPosition(part.from);
        cursor.setPosition(part.to, QTextCursor::KeepAnchor);
        cursor.mergeCharFormat(shown);
    }
}
}

void paintTextBox(QPainter &painter, const TextRow &text, bool darkPage)
{
    InertDocument doc;
    doc.setDefaultFont(textFont());
    doc.setDocumentMargin(0);
    // With its HTML, as on screen: underline, colour and size are kept in tags.
    doc.setMarkdown(toQ(text.markdown), QTextDocument::MarkdownDialectGitHub);
    removePictures(doc);
    markLinks(doc);
    if (darkPage)
        darkenColors(doc);
    doc.setTextWidth(text.width / text.scale);
    painter.save();
    painter.translate(text.x, text.y);
    painter.scale(text.scale, text.scale);
    doc.drawContents(&painter);
    painter.restore();
}
