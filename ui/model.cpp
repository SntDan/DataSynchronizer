#include "model.h"
#include <QColor>
#include <QScrollBar>

namespace ds {
DiffModel::DiffModel(QTreeView *tree) : QAbstractItemModel(tree), view(tree) {
    tree->setModel(this);
    connect(tree, &QTreeView::clicked, this, &DiffModel::expandMore);
}
int DiffModel::rowCount(const QModelIndex &parent) const {
    if (nodes.empty() || parent.column() > 0)
        return 0;
    return int(nodes[parent.isValid() ? parent.internalId() : 0].children.size());
}
QModelIndex DiffModel::index(int row, int column, const QModelIndex &parent) const {
    if (column != 0 || row < 0 || row >= rowCount(parent))
        return {};
    auto id = nodes[parent.isValid() ? parent.internalId() : 0].children[row];
    return createIndex(row, 0, quintptr(id));
}
QModelIndex DiffModel::at(size_t id) const {
    return id ? createIndex(int(nodes[id].row), 0, quintptr(id)) : QModelIndex{};
}
QModelIndex DiffModel::parent(const QModelIndex &index) const {
    return index.isValid() ? at(node(index).parent) : QModelIndex{};
}
QVariant DiffModel::data(const QModelIndex &index, int role) const {
    if (!index.isValid())
        return {};
    const auto &n = node(index);
    if (role == Qt::DisplayRole)
        return qs(n.label);
    if (role != Qt::ForegroundRole)
        return {};
    auto status = qs(n.status);
    if (status == "NEW")
        return QColor("green");
    if (status == "MODIFIED")
        return QColor("orange");
    if (status == "IGNORED" || status == "IGNORED_DIR")
        return QColor("#9a9a9a");
    if (status == "EXTRA" || status == "EXTRA_DIR")
        return QColor(mirror ? "red" : "gray");
    if (!n.more.empty() || status == "READ_ONLY" || status == "PRESERVED_DIR")
        return QColor("gray");
    return {};
}
QString DiffModel::key(size_t id) const {
    const auto &n = nodes[id];
    if (!n.more.empty())
        return key(n.parent) + (n.extra ? "|extra" : "|sync");
    return QString::number(n.group) + ":" + qs(n.rel);
}
void DiffModel::expandMore(const QModelIndex &index) {
    if (index.isValid() && !node(index).more.empty()) {
        pages.insert(key(index.internalId()));
        reveal(index.internalId(), true);
    }
}
// Replace only the Show All row. Qt can retain persistent indexes for siblings.
void DiffModel::reveal(size_t id, bool notify) {
    auto &marker = nodes[id];
    auto &children = nodes[marker.parent].children;
    auto parentIndex = at(marker.parent);
    size_t row = marker.row;
    auto updateRows = [&] {
        for (size_t i = row; i < children.size(); ++i)
            nodes[children[i]].row = i;
    };
    if (notify)
        beginRemoveRows(parentIndex, int(row), int(row));
    std::move(children.begin() + row + 1, children.end(), children.begin() + row);
    children.truncate(children.size() - 1);
    updateRows();
    if (notify)
        endRemoveRows();
    size_t count = marker.more.size();
    if (notify)
        beginInsertRows(parentIndex, int(row), int(row + count - 1));
    size_t previous = children.size();
    children.reserve(previous + count);
    for (size_t i = 0; i < count; ++i)
        children.push_back(0);
    std::move_backward(children.begin() + row, children.begin() + previous, children.end());
    std::copy(marker.more.begin(), marker.more.end(), children.begin() + row);
    marker.more.clear();
    updateRows();
    if (notify)
        endInsertRows();
}
void DiffModel::replace(rust::Vec<Node> next, size_t count, bool preserve) {
    QSet<QString> open;
    QString selection;
    int x = view->horizontalScrollBar()->value(), y = view->verticalScrollBar()->value();
    if (preserve) {
        if (view->currentIndex().isValid())
            selection = key(view->currentIndex().internalId());
        for (size_t i = 1; i < nodes.size(); ++i) {
            if (!nodes[i].children.empty() && view->isExpanded(at(i)))
                open.insert(key(i));
        }
    } else
        pages.clear();
    beginResetModel();
    nodes = std::move(next);
    if (!pages.isEmpty()) {
        for (size_t i = 1; i < nodes.size(); ++i)
            if (!nodes[i].more.empty() && pages.contains(key(i)))
                reveal(i, false);
    }
    endResetModel();
    if (!preserve) {
        if (count < 500)
            view->expandAll();
        else
            view->expandToDepth(count < 5000 ? 1 : 0);
        view->scrollToTop();
        return;
    }
    QModelIndex selected;
    for (size_t i = 1; i < nodes.size(); ++i) {
        const auto &n = nodes[i];
        if (!n.children.empty() && open.contains(key(i)))
            view->expand(at(i));
        if (!selection.isEmpty() && n.row < nodes[n.parent].children.size() &&
            nodes[n.parent].children[n.row] == i && key(i) == selection)
            selected = at(i);
    }
    view->setCurrentIndex(selected);
    view->doItemsLayout();
    view->verticalScrollBar()->setValue(y);
    view->horizontalScrollBar()->setValue(x);
}
} // namespace ds
