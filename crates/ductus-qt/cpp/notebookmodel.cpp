#include "ductus-qt/cpp/notebookmodel.h"

#include <algorithm>

namespace {
using Row = NotebookModel::Row;

template <auto Member>
QVariant field(const Row &row)
{
    return QVariant::fromValue(row.*Member);
}

struct Column { const char *name; QVariant (*value)(const Row &); };

constexpr Column Columns[] = {
    {"name", field<&Row::name>},
    {"path", field<&Row::path>},
    {"depth", field<&Row::depth>},
    {"isFolder", field<&Row::isFolder>},
    {"isPdf", field<&Row::isPdf>},
    {"color", field<&Row::color>},
    {"hasChildren", field<&Row::hasChildren>},
    {"expanded", field<&Row::expanded>},
    {"conflict", field<&Row::conflict>},
    {"isFile", field<&Row::isFile>},
    {"subtitle", field<&Row::subtitle>},
    {"pinned", field<&Row::pinned>},
    {"quick", field<&Row::quick>},
    {"isNotebook", field<&Row::isNotebook>},
    {"section", field<&Row::section>},
    {"notebookName", field<&Row::notebookName>},
    {"kind", field<&Row::kind>},
    {"placeholder", field<&Row::placeholder>},
};

/// The open page's row; the columns' roles follow.
constexpr int CurrentRole = Qt::UserRole;
constexpr int FirstRole = Qt::UserRole + 1;
}

int NotebookModel::rowCount(const QModelIndex &parent) const
{
    return parent.isValid() ? 0 : static_cast<int>(m_rows.size());
}

QVariant NotebookModel::data(const QModelIndex &index, int role) const
{
    if (!index.isValid() || index.row() >= m_rows.size())
        return {};
    const Row &row = m_rows.at(index.row());
    if (role == CurrentRole)
        return !row.isFolder && !row.quick && row.path == m_current;
    const int column = role - FirstRole;
    return column >= 0 && column < int(std::size(Columns)) ? Columns[column].value(row) : QVariant();
}

QHash<int, QByteArray> NotebookModel::roleNames() const
{
    QHash<int, QByteArray> names{{CurrentRole, "isCurrent"}};
    int role = FirstRole;
    for (const Column &column : Columns)
        names.insert(role++, column.name);
    return names;
}

bool NotebookModel::anyExpanded() const
{
    return std::any_of(m_rows.cbegin(), m_rows.cend(), [](const Row &row) { return !row.quick && row.expanded; });
}

void NotebookModel::setRows(QList<Row> rows)
{
    // ListView crashes if section headers come or go under its rows.
    if ((!rows.isEmpty() && !rows.first().section.isEmpty()) != hasSections()) {
        beginResetModel();
        m_rows = std::move(rows);
        endResetModel();
        Q_EMIT rowsChanged();
        return;
    }
    // Only rows that differ are removed and inserted, so views keep their scroll position.
    const auto same = [](const Row &a, const Row &b) { return a.path == b.path && a.section == b.section; };
    const qsizetype shorter = std::min(rows.size(), m_rows.size());
    qsizetype head = 0;
    while (head < shorter && same(rows[head], m_rows[head]))
        ++head;
    qsizetype tail = 0;
    while (tail < shorter - head && same(rows[rows.size() - 1 - tail], m_rows[m_rows.size() - 1 - tail]))
        ++tail;
    if (m_rows.size() - tail > head) {
        beginRemoveRows({}, static_cast<int>(head), static_cast<int>(m_rows.size() - tail - 1));
        m_rows.remove(head, m_rows.size() - tail - head);
        endRemoveRows();
    }
    if (rows.size() - tail > head) {
        beginInsertRows({}, static_cast<int>(head), static_cast<int>(rows.size() - tail - 1));
        m_rows.insert(head, rows.size() - tail - head, Row());
        for (qsizetype i = head; i < rows.size() - tail; ++i)
            m_rows[i] = rows[i];
        endInsertRows();
    }
    m_rows = std::move(rows);
    if (!m_rows.isEmpty())
        Q_EMIT dataChanged(index(0), index(static_cast<int>(m_rows.size()) - 1));
    Q_EMIT rowsChanged();
}

int NotebookModel::treeIndexOf(const QString &path) const
{
    for (qsizetype i = 0; i < m_rows.size(); ++i)
        if (!m_rows[i].quick && m_rows[i].path == path)
            return static_cast<int>(i);
    return -1;
}

void NotebookModel::setCurrent(const QString &path)
{
    if (path == m_current)
        return;
    m_current = path;
    if (!m_rows.isEmpty())
        Q_EMIT dataChanged(index(0), index(static_cast<int>(m_rows.size()) - 1), {CurrentRole});
}
