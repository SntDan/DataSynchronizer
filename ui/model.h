#pragma once
#include "data-synchronizer/src/bridge.rs.h"
#include <QAbstractItemModel>
#include <QTreeView>
#include <QSet>

namespace ds {
template <class T> inline QString qs(const T &value) {
    return QString::fromUtf8(value.data(), qsizetype(value.size()));
}
inline rust::String rs(const QString &value) {
    const auto bytes = value.toUtf8();
    return rust::String(bytes.constData(), bytes.size());
}

class DiffModel final : public QAbstractItemModel {
  public:
    explicit DiffModel(QTreeView *view);
    int columnCount(const QModelIndex & = {}) const override { return 1; }
    int rowCount(const QModelIndex &parent = {}) const override;
    QModelIndex index(int row, int column, const QModelIndex &parent = {}) const override;
    QModelIndex parent(const QModelIndex &index) const override;
    QVariant data(const QModelIndex &index, int role) const override;
    const Node &node(const QModelIndex &index) const { return nodes[index.internalId()]; }
    void replace(rust::Vec<Node> next, size_t count, bool preserve);
    void setMirror(bool value) {
        mirror = value;
        view->viewport()->update();
    }
    void expandMore(const QModelIndex &index);

  private:
    QTreeView *view;
    rust::Vec<Node> nodes;
    bool mirror = false;
    QSet<QString> pages;
    QModelIndex at(size_t id) const;
    QString key(size_t id) const;
    void reveal(size_t id, bool notify);
};
} // namespace ds
