// Include guards: the build reaches headers through two include paths.
#ifndef DUCTUS_NOTEBOOKMODEL_H
#define DUCTUS_NOTEBOOKMODEL_H

#include <QAbstractListModel>
#include <QtQml/qqmlregistration.h>

/// The rows of the sidebar (see TreeRow in ffi.rs).
class NotebookModel : public QAbstractListModel
{
    Q_OBJECT
    QML_ANONYMOUS
    /// Notebooks view: Favorites, Recent and Notebooks headings.
    Q_PROPERTY(bool hasSections READ hasSections NOTIFY rowsChanged)
    Q_PROPERTY(bool anyExpanded READ anyExpanded NOTIFY rowsChanged)

public:
    struct Row {
        QString name;
        QString path;
        int depth = 0;
        bool isFolder = false;
        bool isPdf = false;
        QString color;
        bool hasChildren = false;
        bool expanded = false;
        bool conflict = false;
        bool isFile = false;
        QString subtitle;
        bool pinned = false;
        bool quick = false;
        bool isNotebook = false;
        QString section;
        QString notebookName;
        QString kind;
        QString placeholder;
    };

    using QAbstractListModel::QAbstractListModel;

    int rowCount(const QModelIndex &parent = {}) const override;
    QVariant data(const QModelIndex &index, int role) const override;
    QHash<int, QByteArray> roleNames() const override;

    void setRows(QList<Row> rows);
    void setCurrent(const QString &path);
    const QList<Row> &rows() const { return m_rows; }
    bool hasSections() const { return !m_rows.isEmpty() && !m_rows.first().section.isEmpty(); }
    bool anyExpanded() const;
    Q_INVOKABLE int treeIndexOf(const QString &path) const;

Q_SIGNALS:
    void rowsChanged();

private:
    QList<Row> m_rows;
    QString m_current;
};

#endif
