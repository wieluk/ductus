#include "ductus-qt/cpp/textformatter.h"

#include <QAbstractTextDocumentLayout>
#include <QTextBlock>
#include <QTextCharFormat>
#include <QTextDocument>
#include <QTextList>

#include <algorithm>

namespace {

// Pixel sizes of small, normal, large and huge text; normal is the box's own 16 px.
constexpr int Sizes[] = {13, 0, 22, 30};

// Characters Markdown would take as formatting, backslash-escaped.
QString escaped(const QString &text, bool blockStart, bool inTag)
{
    QString out;
    out.reserve(text.size());
    for (qsizetype i = 0; i < text.size(); ++i) {
        const QChar c = text.at(i);
        // Between two tags Qt takes the backslash off and reads the result as HTML.
        if (inTag && (c == u'<' || c == u'>' || c == u'&')) {
            out += c == u'<' ? QStringLiteral("&lt;") : c == u'>' ? QStringLiteral("&gt;") : QStringLiteral("&amp;");
            continue;
        }
        static const QString special = QStringLiteral("\\`*_~<>[]|&");
        bool escape = special.contains(c);
        // At the start of a block these would begin a heading, list or quote.
        if (blockStart && i == 0 && (c == u'#' || c == u'-' || c == u'+' || c == u'>'))
            escape = true;
        // "1." would begin a numbered list.
        if (blockStart && (c == u'.' || c == u')') && i > 0
            && std::all_of(text.begin(), text.begin() + i, [](QChar d) { return d.isDigit(); }))
            escape = true;
        if (escape)
            out += u'\\';
        out += c;
    }
    return out;
}

/// An address as it may stand in "[…](…)".
QString linkAddress(const QString &href)
{
    QString out;
    for (const QChar c : href) {
        if (c.isSpace() || QStringLiteral("()<>\\").contains(c))
            out += QString::fromLatin1(QString(c).toUtf8().toPercentEncoding());
        else
            out += c;
    }
    return out;
}

/// One line of a fragment, its formats around it.
QString formatted(const QString &text, const QTextCharFormat &c, bool heading, bool blockStart)
{
    // Emphasis markers must touch the text, so spaces stay outside them.
    const qsizetype start = std::find_if(text.begin(), text.end(), [](QChar ch) { return !ch.isSpace(); }) - text.begin();
    qsizetype end = text.size();
    while (end > start && text.at(end - 1).isSpace())
        --end;
    const QString lead = text.left(start);
    const QString core = text.mid(start, end - start);
    if (core.isEmpty())
        return lead;
    QString open;
    QString close;
    QStringList style;
    // Links have the look Qt gives them, not one of their own.
    const bool link = c.isAnchor() && !c.anchorHref().isEmpty();
    if (!link && c.hasProperty(QTextFormat::ForegroundBrush) && c.foreground().style() != Qt::NoBrush)
        style << QStringLiteral("color:") + c.foreground().color().name();
    if (const int px = c.intProperty(QTextFormat::FontPixelSize); px > 0 && !heading)
        style << QStringLiteral("font-size:%1px").arg(px);
    if (!style.isEmpty()) {
        open += QStringLiteral("<span style=\"%1\">").arg(style.join(u';'));
        close.prepend(QStringLiteral("</span>"));
    }
    if (c.fontUnderline() && !link) {
        open += QStringLiteral("<u>");
        close.prepend(QStringLiteral("</u>"));
    }
    const bool inTag = !open.isEmpty();
    if (link) {
        open.prepend(u'[');
        close.append(QStringLiteral("](%1)").arg(linkAddress(c.anchorHref())));
    }
    if (!heading && c.fontWeight() >= QFont::DemiBold) {
        open += QStringLiteral("**");
        close.prepend(QStringLiteral("**"));
    }
    if (c.fontItalic()) {
        open += u'*';
        close.prepend(u'*');
    }
    if (c.fontStrikeOut()) {
        open += QStringLiteral("~~");
        close.prepend(QStringLiteral("~~"));
    }
    return lead + open + escaped(core, blockStart && lead.isEmpty(), inTag) + close + text.mid(end);
}

QString inlineMarkdown(const QTextBlock &block, bool heading)
{
    QString out;
    for (auto it = block.begin(); !it.atEnd(); ++it) {
        const QTextFragment fragment = it.fragment();
        if (!fragment.isValid())
            continue;
        // Line breaks typed with Shift+Enter stay line breaks. Not between tags: Qt drops them there.
        QStringList lines = fragment.text().split(QChar::LineSeparator);
        for (qsizetype i = 0; i < lines.size(); ++i)
            lines[i] = formatted(lines[i], fragment.charFormat(), heading, out.isEmpty() && i == 0);
        out += lines.join(QStringLiteral("\\\n"));
    }
    return out;
}

} // namespace

void TextFormatter::setDocument(QQuickTextDocument *document)
{
    if (document == m_document)
        return;
    m_document = document;
    Q_EMIT documentChanged();
    Q_EMIT formatChanged();
}

void TextFormatter::setCursorPosition(int position)
{
    m_cursorPosition = position;
    Q_EMIT formatChanged();
}

QTextCursor TextFormatter::cursor() const
{
    if (!m_document)
        return {};
    QTextCursor cursor(m_document->textDocument());
    // Emptying a document tells of its cursor only afterwards.
    const int end = m_document->textDocument()->characterCount() - 1;
    if (m_selectionStart != m_selectionEnd) {
        cursor.setPosition(qMin(m_selectionStart, end));
        cursor.setPosition(qMin(m_selectionEnd, end), QTextCursor::KeepAnchor);
    } else {
        cursor.setPosition(qMin(m_cursorPosition, end));
    }
    return cursor;
}

QTextCharFormat TextFormatter::charFormat() const
{
    QTextCursor c = cursor();
    if (c.isNull())
        return {};
    // The format of the first selected character, not the one before it.
    if (c.hasSelection() && c.position() > c.anchor())
        c.setPosition(c.anchor() + 1);
    return c.charFormat();
}

void TextFormatter::mergeFormat(const QTextCharFormat &format)
{
    QTextCursor c = cursor();
    if (c.isNull())
        return;
    if (!c.hasSelection())
        c.select(QTextCursor::WordUnderCursor);
    c.mergeCharFormat(format);
    Q_EMIT formatChanged();
}

void TextFormatter::changeFormat(const std::function<void(QTextCharFormat &)> &change)
{
    QTextCursor c = cursor();
    if (c.isNull())
        return;
    if (!c.hasSelection())
        c.select(QTextCursor::WordUnderCursor);
    const int from = c.selectionStart();
    const int to = c.selectionEnd();
    c.beginEditBlock();
    // Fragment by fragment: some changes take a property away, which merging can't.
    for (int position = from; position < to;) {
        QTextCursor piece(c.document());
        piece.setPosition(position);
        const QTextBlock block = piece.block();
        int end = to;
        for (auto it = block.begin(); !it.atEnd(); ++it) {
            const QTextFragment f = it.fragment();
            if (f.position() <= position && position < f.position() + f.length()) {
                end = qMin(to, f.position() + f.length());
                break;
            }
        }
        if (end <= position)
            end = qMin(to, block.position() + block.length());
        piece.setPosition(qMax(position, block.position()));
        piece.setPosition(end, QTextCursor::KeepAnchor);
        QTextCharFormat format = piece.charFormat();
        if (piece.hasSelection()) {
            QTextCursor probe(c.document());
            probe.setPosition(piece.selectionStart() + 1);
            format = probe.charFormat();
        }
        change(format);
        piece.setCharFormat(format);
        position = qMax(end, position + 1);
    }
    c.endEditBlock();
    Q_EMIT formatChanged();
}

bool TextFormatter::underline() const
{
    return charFormat().fontUnderline();
}

QString TextFormatter::color() const
{
    const QTextCharFormat f = charFormat();
    return !f.isAnchor() && f.hasProperty(QTextFormat::ForegroundBrush) && f.foreground().style() != Qt::NoBrush
               ? f.foreground().color().name()
               : QString();
}

int TextFormatter::size() const
{
    const int px = charFormat().intProperty(QTextFormat::FontPixelSize);
    for (int level = 0; level < 4; ++level)
        if (Sizes[level] == px)
            return level;
    return 1;
}

void TextFormatter::toggleUnderline()
{
    QTextCharFormat f;
    f.setFontUnderline(!underline());
    mergeFormat(f);
}

void TextFormatter::setColor(const QString &color)
{
    changeFormat([&](QTextCharFormat &f) {
        if (color.isEmpty())
            f.clearForeground();
        else
            f.setForeground(QColor(color));
    });
}

void TextFormatter::setSize(int level)
{
    level = qBound(0, level, 3);
    changeFormat([&](QTextCharFormat &f) {
        if (Sizes[level] > 0)
            f.setProperty(QTextFormat::FontPixelSize, Sizes[level]);
        else
            f.clearProperty(QTextFormat::FontPixelSize);
    });
}

QString TextFormatter::markdown(QQuickTextDocument *document) const
{
    if (!document)
        return {};
    const QTextDocument *doc = document->textDocument();
    QString out;
    bool inList = false;
    bool first = true;
    for (QTextBlock block = doc->begin(); block.isValid(); block = block.next()) {
        const QTextList *list = block.textList();
        const int heading = block.blockFormat().headingLevel();
        // Markdown has no empty paragraphs.
        if (!list && heading == 0 && block.text().trimmed().isEmpty())
            continue;
        QString prefix;
        if (list) {
            const int depth = qMax(0, list->format().indent() - 1);
            prefix = QString(depth * 3, u' ')
                     + (list->format().style() == QTextListFormat::ListDecimal
                            ? QString::number(list->itemNumber(block) + 1) + QStringLiteral(". ")
                            : QStringLiteral("- "));
            const auto marker = block.blockFormat().marker();
            if (marker != QTextBlockFormat::MarkerType::NoMarker)
                prefix += marker == QTextBlockFormat::MarkerType::Checked ? QStringLiteral("[x] ")
                                                                          : QStringLiteral("[ ] ");
        } else if (heading > 0) {
            prefix = QString(qMin(heading, 6), u'#') + u' ';
        }
        if (!first)
            out += list && inList ? QStringLiteral("\n") : QStringLiteral("\n\n");
        out += prefix + inlineMarkdown(block, heading > 0);
        inList = list != nullptr;
        first = false;
    }
    return out;
}

void TextFormatter::clear(QQuickTextDocument *document)
{
    if (!document)
        return;
    QTextDocument *doc = document->textDocument();
    doc->clear();
    QTextCursor c(doc);
    c.setBlockFormat(QTextBlockFormat());
    c.setCharFormat(QTextCharFormat());
    Q_EMIT formatChanged();
}

bool TextFormatter::bold() const
{
    return charFormat().fontWeight() >= QFont::DemiBold;
}

bool TextFormatter::italic() const
{
    return charFormat().fontItalic();
}

bool TextFormatter::strikeOut() const
{
    return charFormat().fontStrikeOut();
}

int TextFormatter::heading() const
{
    const QTextCursor c = cursor();
    return c.isNull() ? 0 : c.blockFormat().headingLevel();
}

int TextFormatter::list() const
{
    const QTextCursor c = cursor();
    if (c.isNull() || !c.currentList())
        return 0;
    if (c.blockFormat().marker() != QTextBlockFormat::MarkerType::NoMarker)
        return 3;
    const auto style = c.currentList()->format().style();
    return style == QTextListFormat::ListDecimal ? 2 : 1;
}

QString TextFormatter::link() const
{
    return charFormat().anchorHref();
}

int TextFormatter::insertLink(const QString &url, const QString &name)
{
    QTextCursor c = cursor();
    if (c.isNull())
        return 0;
    c.beginEditBlock();
    if (!c.hasSelection()) {
        QTextCharFormat plain = c.charFormat();
        plain.clearProperty(QTextFormat::IsAnchor);
        plain.clearProperty(QTextFormat::AnchorHref);
        const int start = c.position();
        const bool spaced = c.document()->characterAt(start).isSpace() && !c.atBlockEnd();
        // What is typed next isn't part of the link.
        c.insertText(spaced ? name : name + u' ', plain);
        c.setPosition(start);
        c.setPosition(start + int(name.size()), QTextCursor::KeepAnchor);
    }
    const int end = c.selectionEnd();
    QTextCharFormat link;
    link.setAnchor(true);
    link.setAnchorHref(url);
    c.mergeCharFormat(link);
    c.endEditBlock();
    Q_EMIT formatChanged();
    return end + (c.document()->characterAt(end).isSpace() ? 1 : 0);
}

void TextFormatter::removeLink()
{
    const QString url = link();
    QTextCursor c = cursor();
    if (c.isNull() || url.isEmpty())
        return;
    // Its parts may differ in format.
    const QTextBlock block = c.block();
    c.beginEditBlock();
    for (int at = 0; at < block.length() - 1; ++at) {
        QTextCursor letter(block);
        letter.setPosition(block.position() + at);
        letter.setPosition(block.position() + at + 1, QTextCursor::KeepAnchor);
        QTextCharFormat format = letter.charFormat();
        if (format.anchorHref() != url)
            continue;
        for (const int property : {QTextFormat::IsAnchor, QTextFormat::AnchorHref, QTextFormat::ForegroundBrush})
            format.clearProperty(property);
        letter.setCharFormat(format);
    }
    c.endEditBlock();
    Q_EMIT formatChanged();
}

void TextFormatter::toggleBold()
{
    QTextCharFormat f;
    f.setFontWeight(bold() ? QFont::Normal : QFont::Bold);
    mergeFormat(f);
}

void TextFormatter::toggleItalic()
{
    QTextCharFormat f;
    f.setFontItalic(!italic());
    mergeFormat(f);
}

void TextFormatter::toggleStrikeOut()
{
    QTextCharFormat f;
    f.setFontStrikeOut(!strikeOut());
    mergeFormat(f);
}

void TextFormatter::setHeading(int level)
{
    QTextCursor c = cursor();
    if (c.isNull())
        return;
    // Heading sizes relative to the 16 px body text, as Markdown viewers show them.
    static constexpr int sizes[] = {0, 3, 2, 1};
    level = qBound(0, level, 3);
    c.beginEditBlock();
    QTextBlockFormat block;
    block.setHeadingLevel(level);
    c.mergeBlockFormat(block);
    QTextCharFormat chars;
    chars.setFontWeight(level > 0 ? QFont::Bold : QFont::Normal);
    chars.setProperty(QTextFormat::FontSizeAdjustment, sizes[level]);
    QTextCursor whole = c;
    whole.setPosition(c.selectionStart());
    whole.movePosition(QTextCursor::StartOfBlock);
    whole.setPosition(c.selectionEnd(), QTextCursor::KeepAnchor);
    whole.movePosition(QTextCursor::EndOfBlock, QTextCursor::KeepAnchor);
    whole.mergeCharFormat(chars);
    c.endEditBlock();
    Q_EMIT formatChanged();
}

bool TextFormatter::autoFormat()
{
    QTextCursor c = cursor();
    if (c.isNull() || c.hasSelection())
        return false;
    const QString typed = c.block().text().left(c.positionInBlock());
    int list = 0;
    int heading = 0;
    if (typed == u"[]" || typed == u"[ ]")
        list = 3;
    else if (typed == u"-" || typed == u"*")
        list = 1;
    else if (typed == u"1.")
        list = 2;
    else if (typed == u"#" || typed == u"##" || typed == u"###")
        heading = static_cast<int>(typed.size());
    else
        return false;
    c.beginEditBlock();
    c.movePosition(QTextCursor::StartOfBlock, QTextCursor::KeepAnchor);
    c.removeSelectedText();
    c.endEditBlock();
    m_selectionStart = m_selectionEnd = m_cursorPosition = c.position();
    // "- [ ]": a box joins the list the dash began.
    if (list > 0 && (this->list() == 0 || (list == 3 && this->list() == 1)))
        toggleList(list);
    else if (heading > 0)
        setHeading(heading);
    return true;
}

bool TextFormatter::toggleCheckbox(QQuickTextDocument *document, QPointF at) const
{
    if (!document)
        return false;
    const QTextBlock block = document->textDocument()->documentLayout()->blockWithMarkerAt(at);
    if (!block.isValid())
        return false;
    const auto marker = block.blockFormat().marker();
    if (marker == QTextBlockFormat::MarkerType::NoMarker)
        return false;
    QTextBlockFormat format;
    format.setMarker(marker == QTextBlockFormat::MarkerType::Checked ? QTextBlockFormat::MarkerType::Unchecked
                                                                     : QTextBlockFormat::MarkerType::Checked);
    QTextCursor(block).mergeBlockFormat(format);
    return true;
}

void TextFormatter::toggleList(int kind)
{
    QTextCursor c = cursor();
    if (c.isNull())
        return;
    c.beginEditBlock();
    if (list() == kind) {
        QTextBlockFormat block = c.blockFormat();
        block.setObjectIndex(-1);
        block.setIndent(0);
        block.setMarker(QTextBlockFormat::MarkerType::NoMarker);
        if (QTextList *current = c.currentList()) {
            for (int i = current->count() - 1; i >= 0; --i)
                current->remove(current->item(i));
        }
        c.setBlockFormat(block);
    } else {
        QTextListFormat format;
        format.setStyle(kind == 2 ? QTextListFormat::ListDecimal : QTextListFormat::ListDisc);
        if (QTextList *current = c.currentList())
            current->setFormat(format);
        else
            c.createList(format);
        QTextBlockFormat box;
        box.setMarker(kind == 3 ? QTextBlockFormat::MarkerType::Unchecked
                                : QTextBlockFormat::MarkerType::NoMarker);
        c.mergeBlockFormat(box);
    }
    c.endEditBlock();
    Q_EMIT formatChanged();
}
