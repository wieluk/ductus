#include "ductus-qt/cpp/textmarks.h"
#include "ductus-qt/src/ffi.cxxqt.h"

#include <QRegularExpression>
#include <QSyntaxHighlighter>
#include <QTextBlock>
#include <QTextCursor>
#include <QTextDocument>

using namespace Qt::StringLiterals;

QColor darkPageColor(const QColor &color)
{
    QColor out = QColor::fromRgb(dark_page_color(color.rgb()));
    out.setAlpha(color.alpha());
    return out;
}

QTextCharFormat shownFormat(const QTextCharFormat &format, bool darkPage)
{
    QTextCharFormat shown;
    if (format.isAnchor() && !format.anchorHref().isEmpty()) {
        const QColor blue(0x1f, 0x4f, 0xd1);
        shown.setForeground(darkPage ? darkPageColor(blue) : blue);
        shown.setFontUnderline(true);
    } else if (darkPage && format.hasProperty(QTextFormat::ForegroundBrush)
               && format.foreground().style() != Qt::NoBrush) {
        shown.setForeground(darkPageColor(format.foreground().color()));
    }
    return shown;
}

void clearLink(QTextCharFormat &format)
{
    for (const int property : {QTextFormat::IsAnchor, QTextFormat::AnchorHref, QTextFormat::ForegroundBrush})
        format.clearProperty(property);
}

namespace {
const QColor TagColor(0x7b, 0x2f, 0xd1);

/// As the search index reads them.
const QRegularExpression &tagPattern()
{
    static const QRegularExpression pattern(u"(?<![\\w#&/])#\\p{L}(?:[\\w-]*[\\p{L}\\p{N}])?"_s,
                                            QRegularExpression::UseUnicodePropertiesOption);
    return pattern;
}

class Highlighter : public QSyntaxHighlighter
{
public:
    using QSyntaxHighlighter::QSyntaxHighlighter;

    bool darkPage = false;
    QStringList missingLinks;

protected:
    void highlightBlock(const QString &text) override
    {
        QTextCharFormat tag;
        tag.setForeground(darkPage ? darkPageColor(TagColor) : TagColor);
        tag.setFontWeight(QFont::DemiBold);
        for (auto it = tagPattern().globalMatch(text); it.hasNext();) {
            const QRegularExpressionMatch match = it.next();
            setFormat(int(match.capturedStart()), int(match.capturedLength()), tag);
        }
        const QTextBlock block = currentBlock();
        for (auto it = block.begin(); !it.atEnd(); ++it) {
            const QTextFragment part = it.fragment();
            QTextCharFormat shown = shownFormat(part.charFormat(), darkPage);
            if (part.charFormat().isAnchor() && missingLinks.contains(part.charFormat().anchorHref()))
                shown.setFontStrikeOut(true);
            if (!shown.isEmpty())
                setFormat(part.position() - block.position(), part.length(), shown);
        }
    }
};

QString hrefAt(QTextDocument *document, int position)
{
    if (position < 0 || position >= document->characterCount() - 1)
        return {};
    QTextCursor cursor(document);
    cursor.setPosition(position + 1);
    return cursor.charFormat().anchorHref();
}
}

void TextMarks::setDocument(QQuickTextDocument *document)
{
    if (document == m_document)
        return;
    if (m_document)
        disconnect(m_document->textDocument(), nullptr, this, nullptr);
    m_document = document;
    delete m_highlighter;
    if (m_document)
        connect(m_document->textDocument(), &QTextDocument::contentsChange, this, &TextMarks::leaveLink);
    apply();
    Q_EMIT changed();
}

void TextMarks::setDarkPage(bool on)
{
    if (on == m_darkPage)
        return;
    m_darkPage = on;
    apply();
    Q_EMIT changed();
}

QString TextMarks::tagAt(int position) const
{
    if (!m_document)
        return {};
    const QTextBlock block = m_document->textDocument()->findBlock(position);
    const int at = position - block.position();
    for (auto it = tagPattern().globalMatch(block.text()); it.hasNext();) {
        const QRegularExpressionMatch match = it.next();
        if (match.capturedStart() <= at && at <= match.capturedEnd())
            return match.captured();
    }
    return {};
}

void TextMarks::setMissingLinks(const QStringList &links)
{
    if (links == m_missingLinks)
        return;
    m_missingLinks = links;
    apply();
    Q_EMIT changed();
}

void TextMarks::leaveLink(int position, int removed, int added)
{
    // Typing, one letter or a word from a keyboard's suggestions; not a page being loaded.
    if (removed > 0 || added == 0 || position == 0)
        return;
    QTextDocument *document = m_document->textDocument();
    const QString link = hrefAt(document, position - 1);
    if (link.isEmpty() || hrefAt(document, position) != link || hrefAt(document, position + added) == link)
        return;
    // Not while the document is still telling about the change.
    QMetaObject::invokeMethod(this, [this, position, added, link] {
        if (!m_document || hrefAt(m_document->textDocument(), position) != link)
            return;
        QTextCursor cursor(m_document->textDocument());
        cursor.setPosition(position);
        cursor.setPosition(qMin(position + added, m_document->textDocument()->characterCount() - 1),
                           QTextCursor::KeepAnchor);
        QTextCharFormat format = cursor.charFormat();
        clearLink(format);
        cursor.joinPreviousEditBlock();
        cursor.setCharFormat(format);
        cursor.endEditBlock();
    }, Qt::QueuedConnection);
}

void TextMarks::apply()
{
    if (!m_document)
        return;
    if (!m_highlighter)
        m_highlighter = new Highlighter(m_document->textDocument());
    auto *highlighter = static_cast<Highlighter *>(m_highlighter.data());
    highlighter->darkPage = m_darkPage;
    highlighter->missingLinks = m_missingLinks;
    m_highlighter->rehighlight();
}
