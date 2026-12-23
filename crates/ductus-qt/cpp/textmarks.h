// Include guards: the build reaches headers through two include paths.
#ifndef DUCTUS_TEXTMARKS_H
#define DUCTUS_TEXTMARKS_H

#include <QColor>
#include <QObject>
#include <QPointer>
#include <QQuickTextDocument>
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

public:
    using QObject::QObject;

    QQuickTextDocument *document() const { return m_document; }
    void setDocument(QQuickTextDocument *document);
    bool darkPage() const { return m_darkPage; }
    void setDarkPage(bool on);

Q_SIGNALS:
    void changed();

private:
    void apply();

    QPointer<QQuickTextDocument> m_document;
    QPointer<QSyntaxHighlighter> m_highlighter;
    bool m_darkPage = false;
};

/// A colour as dark pages show it.
QColor darkPageColor(const QColor &color);

#endif
