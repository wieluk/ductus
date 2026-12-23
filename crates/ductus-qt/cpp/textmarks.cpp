#include "ductus-qt/cpp/textmarks.h"
#include "ductus-qt/src/ffi.cxxqt.h"

#include <QSyntaxHighlighter>
#include <QTextBlock>
#include <QTextDocument>

QColor darkPageColor(const QColor &color)
{
    QColor out = QColor::fromRgb(dark_page_color(color.rgb()));
    out.setAlpha(color.alpha());
    return out;
}

namespace {
class Highlighter : public QSyntaxHighlighter
{
public:
    using QSyntaxHighlighter::QSyntaxHighlighter;

    bool darkPage = false;

protected:
    void highlightBlock(const QString &) override
    {
        if (!darkPage)
            return;
        const QTextBlock block = currentBlock();
        for (auto it = block.begin(); !it.atEnd(); ++it) {
            const QTextFragment part = it.fragment();
            const QTextCharFormat format = part.charFormat();
            if (!format.hasProperty(QTextFormat::ForegroundBrush) || format.foreground().style() == Qt::NoBrush)
                continue;
            QTextCharFormat shown;
            shown.setForeground(darkPageColor(format.foreground().color()));
            setFormat(part.position() - block.position(), part.length(), shown);
        }
    }
};
}

void TextMarks::setDocument(QQuickTextDocument *document)
{
    if (document == m_document)
        return;
    m_document = document;
    delete m_highlighter;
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

void TextMarks::apply()
{
    if (!m_document || (!m_darkPage && !m_highlighter))
        return;
    if (!m_highlighter)
        m_highlighter = new Highlighter(m_document->textDocument());
    static_cast<Highlighter *>(m_highlighter.data())->darkPage = m_darkPage;
    m_highlighter->rehighlight();
}
