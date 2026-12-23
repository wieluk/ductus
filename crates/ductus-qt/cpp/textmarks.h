// Include guards: the build reaches headers through two include paths.
#ifndef DUCTUS_TEXTMARKS_H
#define DUCTUS_TEXTMARKS_H

#include <QColor>
#include <QObject>
#include <QPointer>
#include <QQuickTextDocument>
#include <QStringList>
#include <QTextCharFormat>
#include <QtQml/qqmlregistration.h>

class QSyntaxHighlighter;

/// How a text box looks beyond its own formats, which stay as they are.
class TextMarks : public QObject
{
    Q_OBJECT
    QML_ELEMENT

    Q_PROPERTY(QQuickTextDocument *document READ document WRITE setDocument NOTIFY changed)
    /// Colours chosen for white paper are shown as dark pages show them.
    Q_PROPERTY(bool darkPage READ darkPage WRITE setDarkPage NOTIFY changed)
    /// Addresses of links whose page is gone, which are struck through.
    Q_PROPERTY(QStringList missingLinks READ missingLinks WRITE setMissingLinks NOTIFY changed)

public:
    using QObject::QObject;

    QQuickTextDocument *document() const { return m_document; }
    void setDocument(QQuickTextDocument *document);
    bool darkPage() const { return m_darkPage; }
    void setDarkPage(bool on);
    QStringList missingLinks() const { return m_missingLinks; }
    void setMissingLinks(const QStringList &links);

    /// The tag at a position of the text, with its "#", or "".
    Q_INVOKABLE QString tagAt(int position) const;

Q_SIGNALS:
    void changed();

private:
    void apply();
    /// What is typed right after a link isn't part of it.
    void leaveLink(int position, int removed, int added);

    QPointer<QQuickTextDocument> m_document;
    QPointer<QSyntaxHighlighter> m_highlighter;
    bool m_darkPage = false;
    QStringList m_missingLinks;
};

/// How links and colours look on the page, beyond the text's own format; empty for plain text.
QTextCharFormat shownFormat(const QTextCharFormat &format, bool darkPage);

/// Leaves a link's text without the link.
void clearLink(QTextCharFormat &format);

/// A colour as dark pages show it.
QColor darkPageColor(const QColor &color);

#endif
