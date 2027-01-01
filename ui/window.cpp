#include "model.h"
#include <QtWidgets>
#include <stdexcept>
#ifdef Q_OS_WIN
#include <windows.h>
#endif

static_assert(QT_VERSION == QT_VERSION_CHECK(6, 12, 0), "Use Qt Widgets 6.12.0");
namespace ds {
constexpr auto menuStyle = "QMenu { padding: 3px; }QMenu::item { padding: 6px 16px 6px 8px; }";

class PathStyle final : public QProxyStyle {
  public:
    int pixelMetric(PixelMetric metric, const QStyleOption *option,
                    const QWidget *widget) const override {
        if (metric == PM_MenuButtonIndicator && qobject_cast<const QToolButton *>(widget))
            return 22;
        return QProxyStyle::pixelMetric(metric, option, widget);
    }
    void drawPrimitive(PrimitiveElement element, const QStyleOption *option, QPainter *painter,
                       const QWidget *widget) const override {
        if (element == PE_IndicatorArrowDown && option && qobject_cast<const QToolButton *>(widget)) {
            QStyleOption adjusted(*option);
            adjusted.rect = QRect(0, 0, 12, 8);
            adjusted.rect.moveCenter(option->rect.center() - QPoint(0, 1));
            QProxyStyle::drawPrimitive(element, &adjusted, painter, widget);
        } else
            QProxyStyle::drawPrimitive(element, option, painter, widget);
    }
};
class ElidedLabel final : public QLabel {
    QString suffix;

  public:
    explicit ElidedLabel(QString end = "…") : suffix(std::move(end)) {
        setTextFormat(Qt::PlainText);
        setSizePolicy(QSizePolicy::Ignored, QSizePolicy::Preferred);
    }
    QSize sizeHint() const override { return {0, fontMetrics().height()}; }
    QSize minimumSizeHint() const override { return sizeHint(); }
    void display(const QString &s) {
        setText(s);
        setToolTip(s);
    }
    QString elided() const {
        auto line = text().replace('\n', ' ');
        auto fm = fontMetrics();
        int width = contentsRect().width();
        if (fm.horizontalAdvance(line) <= width)
            return line;
        width -= qMax(0, fm.horizontalAdvance(suffix) - fm.horizontalAdvance("…"));
        auto result = fm.elidedText(line, Qt::ElideRight, qMax(0, width));
        if (result.endsWith("…")) {
            result.chop(1);
            result += suffix;
        }
        return result;
    }
    void paintEvent(QPaintEvent *) override {
        QPainter p(this);
        style()->drawItemText(&p, contentsRect(), int(alignment()) | int(Qt::TextSingleLine), palette(),
                              isEnabled(), elided(), QPalette::WindowText);
    }
};
static void showEnd(QLineEdit *edit) {
    edit->deselect();
    edit->setCursorPosition(int(edit->text().size()));
}
struct Picker {
    QLineEdit *edit = new QLineEdit;
    QToolButton *button = new QToolButton;
    QMenu *menu = new QMenu(button);
    QAction *folder = menu->addAction(QString{});
    QAction *file = menu->addAction(QString{});
    void add(QHBoxLayout *layout, QStyle *style) {
        edit->setMinimumWidth(100);
        button->setStyle(style);
        button->setToolButtonStyle(Qt::ToolButtonTextOnly);
        button->setPopupMode(QToolButton::MenuButtonPopup);
        button->setFixedSize(91, 28);
        menu->setStyleSheet(menuStyle);
        button->setMenu(menu);
        QObject::connect(button, &QToolButton::clicked, button, &QToolButton::showMenu);
        QObject::connect(edit, &QLineEdit::editingFinished, edit, [this] { showEnd(edit); });
        layout->addWidget(edit, 1);
        layout->addWidget(button);
    }
};
struct Row final : QFrame {
    QLabel *number = new QLabel;
    Picker source, target;
    QPushButton *remove = new QPushButton;
    QString kind;
    explicit Row(QStyle *style) {
        setObjectName("directoryGroup");
        setStyleSheet("QFrame#directoryGroup { border: 1px solid palette(mid); border-radius: 6px; "
                      "background-color: palette(base);}");
        auto layout = new QHBoxLayout(this);
        layout->setContentsMargins(8, 6, 8, 6);
        layout->setSpacing(4);
        number->setFixedWidth(52);
        layout->addWidget(number);
        source.add(layout, style);
        auto arrow = new QLabel("→");
        arrow->setAlignment(Qt::AlignCenter);
        arrow->setFixedWidth(24);
        arrow->setStyleSheet("QLabel { font-size: 14pt; font-weight: 600; }");
        layout->addWidget(arrow);
        target.add(layout, style);
        remove->setFixedSize(96, 28);
        layout->addWidget(remove);
    }
    void load(const Paths &pair) {
        QSignalBlocker a(source.edit), b(target.edit);
        source.edit->setText(qs(pair.source));
        target.edit->setText(qs(pair.target));
        showEnd(source.edit);
        showEnd(target.edit);
        kind = qs(pair.kind);
    }
};

class Window final : public QMainWindow {
    rust::Box<Engine> engine;
    PathStyle *pathStyle = new PathStyle;
    QPushButton *add = new QPushButton, *settings = new QPushButton, *save = new QPushButton,
                *scan = new QPushButton, *sync = new QPushButton, *stop = new QPushButton;
    QWidget *groups = new QWidget;
    QVBoxLayout *groupLayout = new QVBoxLayout(groups);
    QScrollArea *scroll = new QScrollArea;
    QList<Row *> rows;
    QTreeView *view = new QTreeView;
    DiffModel *model = new DiffModel(view);
    ElidedLabel *status = new ElidedLabel, *file = new ElidedLabel("...");
    QLabel *speed = new QLabel;
    QProgressBar *progress = new QProgressBar;
    QTimer timer;
    bool closing = false, prompt = false, scanned = false;
    qreal dpr = devicePixelRatioF();
    QString t(const char *key) const { return qs(engine->text(key)); }
    bool busy() const { return engine->phase() != Phase::Idle; }
    void warn(const QString &s) { QMessageBox::warning(this, t("warn_title"), s); }
    void build();
    void addRow(const Paths &pair);
    void choose(Row *row, bool destination, bool fileMode);
    void resizeRows();
    void translate();
    void showSettings();
    void setupSettings(QDialog &dialog);
    void contextMenu(QPoint point);
    void invalidate();
    void controls();
    void startScan();
    void started();
    void poll();
    rust::Vec<Paths> paths() const;
    bool event(QEvent *event) override;
    void closeEvent(QCloseEvent *event) override;
#ifdef DS_UI_TESTS
    friend void verify_ui(rust::Str);
#endif
  public:
    explicit Window(const QString &dir) : engine(ds::create(rs(dir))) {
        resize(880, 600);
        pathStyle->setParent(this);
        build();
        auto pairs = engine->paths();
        if (pairs.empty())
            addRow(Paths{});
        for (const auto &pair : pairs)
            addRow(pair);
        resizeRows();
        translate();
        controls();
        if (!engine->startup_error().empty())
            QTimer::singleShot(0, this, [this] { warn(qs(engine->startup_error())); });
    }
};

void Window::build() {
    auto center = new QWidget;
    center->setStyleSheet("QLabel, QCheckBox, QLineEdit { font-size: 10pt; }QPushButton, QToolButton { "
                          "font-size: 10pt; }");
    auto layout = new QVBoxLayout(center);
    layout->setContentsMargins(12, 12, 12, 12);
    layout->setSpacing(10);
    auto toolbar = new QHBoxLayout;
    toolbar->setContentsMargins(0, 0, 9, 0);
    toolbar->setSpacing(4);
    auto title = new QLabel(" DataSynchronizer");
    title->setStyleSheet("QLabel { font-size: 15pt; font-weight: 700; }");
    settings->setFixedSize(91, 30);
    add->setFixedSize(96, 30);
    toolbar->addWidget(title);
    toolbar->addStretch();
    toolbar->addWidget(settings);
    toolbar->addWidget(add);
    groupLayout->setContentsMargins(0, 0, 0, 0);
    groupLayout->setSpacing(6);
    groupLayout->setAlignment(Qt::AlignTop);
    scroll->setWidgetResizable(true);
    scroll->setHorizontalScrollBarPolicy(Qt::ScrollBarAlwaysOff);
    scroll->setVerticalScrollBarPolicy(Qt::ScrollBarAsNeeded);
    scroll->setStyleSheet("QScrollArea { border: none; }");
    scroll->setWidget(groups);
    view->setHeaderHidden(true);
    view->setUniformRowHeights(true);
    view->setIndentation(18);
    view->setContextMenuPolicy(Qt::CustomContextMenu);
    auto actions = new QHBoxLayout;
    actions->setSpacing(8);
    for (auto button : {scan, sync}) {
        button->setStyleSheet("QPushButton { font-size: 12pt; font-weight: 600; padding: 0 14px; }");
        button->setFixedSize(200, 40);
        actions->addWidget(button);
    }
    stop->setFixedSize(69, 30);
    save->setFixedSize(96, 30);
    auto right = new QHBoxLayout;
    right->setSpacing(26);
    right->addWidget(stop);
    right->addWidget(save);
    auto operations = new QGridLayout;
    operations->setContentsMargins(3, 0, 9, 0);
    operations->setHorizontalSpacing(8);
    operations->addLayout(actions, 0, 1, Qt::AlignCenter);
    operations->addLayout(right, 0, 2, Qt::AlignRight | Qt::AlignVCenter);
    for (int column : {0, 2}) {
        operations->setColumnMinimumWidth(column, 180);
        operations->setColumnStretch(column, 1);
    }
    status->setStyleSheet("QLabel { font-size: 10pt; font-weight: normal; }");
    status->display(t("ready"));
    speed->setAlignment(Qt::AlignRight | Qt::AlignVCenter);
    speed->setMinimumWidth(80);
    speed->setStyleSheet("QLabel { font-size: 9pt; }");
    progress->setTextVisible(false);
    progress->setRange(0, 100);
    progress->setValue(0);
    progress->setFixedSize(260, 10);
    auto footer = new QHBoxLayout;
    footer->setSpacing(10);
    footer->addWidget(status, 1);
    footer->addWidget(file, 1);
    footer->addWidget(speed);
    footer->addWidget(progress, 0, Qt::AlignRight | Qt::AlignVCenter);
    layout->addLayout(toolbar);
    layout->addWidget(scroll);
    layout->addLayout(operations);
    layout->addWidget(view, 1);
    layout->addLayout(footer);
    setCentralWidget(center);
    timer.setInterval(50);
    connect(&timer, &QTimer::timeout, this, &Window::poll);
    connect(view, &QTreeView::customContextMenuRequested, this, &Window::contextMenu);
    connect(settings, &QPushButton::clicked, this, &Window::showSettings);
    connect(add, &QPushButton::clicked, this, [this] {
        addRow(Paths{});
        translate();
        resizeRows();
        invalidate();
    });
    connect(save, &QPushButton::clicked, this, [this] {
        try {
            engine->save_paths(paths());
            status->display(t("pairs_saved"));
        } catch (const std::exception &e) {
            warn(t("settings_error").replace("{}", QString::fromUtf8(e.what())));
        }
    });
    connect(scan, &QPushButton::clicked, this, &Window::startScan);
    connect(sync, &QPushButton::clicked, this, [this] {
        try {
            engine->prepare();
            started();
        } catch (const std::exception &e) {
            warn(QString::fromUtf8(e.what()));
        }
    });
    connect(stop, &QPushButton::clicked, this, [this] {
        engine->cancel();
        stop->setEnabled(false);
        status->display(t("stopping"));
    });
}
void Window::addRow(const Paths &pair) {
    auto row = new Row(pathStyle);
    row->load(pair);
    groupLayout->addWidget(row);
    rows.push_back(row);
    for (bool dest : {false, true}) {
        auto &picker = dest ? row->target : row->source;
        connect(picker.edit, &QLineEdit::textChanged, this, &Window::invalidate);
        connect(picker.folder, &QAction::triggered, row,
                [this, row, dest] { choose(row, dest, false); });
        connect(picker.file, &QAction::triggered, row, [this, row, dest] { choose(row, dest, true); });
    }
    connect(row->remove, &QPushButton::clicked, row, [this, row] {
        if (rows.size() == 1) {
            row->source.edit->clear();
            row->target.edit->clear();
            row->kind = "directory";
        } else {
            rows.removeOne(row);
            groupLayout->removeWidget(row);
            row->hide();
            row->deleteLater();
            translate();
            resizeRows();
        }
        invalidate();
    });
}
void Window::resizeRows() {
    int area = qMin(50 * int(rows.size()), 300);
    scroll->setFixedHeight(area);
    auto screen = QApplication::primaryScreen();
    resize(width(), qMin(518 + area, screen ? screen->availableGeometry().height() - 80 : 900));
}
void Window::choose(Row *row, bool dest, bool fileMode) {
    auto editor = dest ? row->target.edit : row->source.edit;
    auto current = editor->text().trimmed();
    QString path;
    if (fileMode) {
        auto start =
            current.isEmpty() || QFileInfo(current).isDir() ? current : QFileInfo(current).path();
        path = dest ? QFileDialog::getSaveFileName(this, t("browse_dst_file"), start)
                    : QFileDialog::getOpenFileName(this, t("browse_src_file"), start);
    } else
        path = QFileDialog::getExistingDirectory(this, t(dest ? "browse_dst" : "browse_src"), current);
    if (path.isEmpty())
        return;
    editor->setText(path);
    if (dest)
        row->kind = fileMode ? "file" : "directory";
    showEnd(editor);
    invalidate();
}
rust::Vec<Paths> Window::paths() const {
    rust::Vec<Paths> result;
    for (auto row : rows)
        result.push_back(
            Paths{rs(row->source.edit->text()), rs(row->target.edit->text()), rs(row->kind)});
    return result;
}
void Window::translate() {
    setWindowTitle(t("title"));
    settings->setText(t("settings_btn"));
    add->setText(t("add_group_btn"));
    save->setText(t("save_pairs"));
    scan->setText(t("scan_btn"));
    sync->setText(t("sync_btn"));
    stop->setText(t("stop_btn"));
    int n = 0;
    for (auto row : rows) {
        row->number->setText(t("group_label").replace("{}", QString::number(++n)));
        row->remove->setText(t("remove_group_btn"));
        for (bool dest : {false, true}) {
            auto &picker = dest ? row->target : row->source;
            picker.edit->setPlaceholderText(t(dest ? "target_placeholder" : "source_placeholder"));
            picker.button->setText(t("change_btn"));
            picker.folder->setText(t("choose_folder"));
            picker.file->setText(t(dest ? "choose_target_file" : "choose_file"));
        }
    }
    model->setMirror(engine->mirror());
}

void Window::setupSettings(QDialog &dialog) {
    dialog.setWindowTitle(t("settings_btn"));
    auto layout = new QVBoxLayout(&dialog);
    layout->setContentsMargins(20, 20, 20, 16);
    layout->setSpacing(16);
    auto language = new QComboBox;
    language->addItem("中文", "zh_CN");
    language->addItem("English", "en_US");
    language->setCurrentIndex(engine->chinese() ? 0 : 1);
    layout->addWidget(language);
    auto mirror = new QCheckBox(t("mirror_chk"));
    mirror->setStyleSheet("QCheckBox:checked { color: red; }");
    mirror->setChecked(engine->mirror());
    auto verify = new QCheckBox(t("verify_chk"));
    verify->setChecked(engine->verify());
    verify->setToolTip(t("verify_tip"));
    layout->addWidget(mirror);
    layout->addWidget(verify);
    auto buttons = new QHBoxLayout;
    auto apply = new QPushButton(t("settings_apply"));
    auto cancel = new QPushButton(t("settings_cancel"));
    apply->setDefault(true);
    buttons->addStretch();
    buttons->addWidget(apply);
    buttons->addWidget(cancel);
    layout->addLayout(buttons);
    connect(cancel, &QPushButton::clicked, &dialog, &QDialog::reject);
    connect(apply, &QPushButton::clicked, &dialog, [this, &dialog, language, verify, mirror] {
        bool reset = engine->verify() != verify->isChecked();
        const char *key = nullptr;
        for (auto k : {"ready", "pairs_saved", "scan_stopped", "sync_done"})
            if (status->text() == t(k))
                key = k;
        try {
            engine->settings(language->currentIndex() == 0, verify->isChecked(), mirror->isChecked());
        } catch (const std::exception &e) {
            QMessageBox::warning(&dialog, t("warn_title"),
                                 t("settings_error").replace("{}", QString::fromUtf8(e.what())));
            return;
        }
        translate();
        if (reset)
            invalidate();
        else if (key)
            status->display(t(key));
        else if (scanned)
            status->display(qs(engine->summary()));
        controls();
        dialog.accept();
    });
}
void Window::showSettings() {
    QDialog dialog(this);
    setupSettings(dialog);
    dialog.exec();
}
void Window::invalidate() {
    if (busy() || !scanned)
        return;
    scanned = false;
    engine->clear();
    model->replace({}, 0, false);
    progress->setRange(0, 100);
    progress->setValue(0);
    status->display(t("ready"));
    controls();
}
void Window::controls() {
    bool idle = !busy() && !closing;
    for (auto button : {add, settings, save, scan})
        button->setEnabled(idle);
    groups->setEnabled(idle);
    sync->setEnabled(idle && engine->can_sync());
    auto phase = engine->phase();
    stop->setVisible(phase == Phase::Scan);
    stop->setEnabled(phase == Phase::Scan);
    file->setVisible(phase == Phase::Sync);
    speed->setVisible(phase == Phase::Sync);
    if (phase != Phase::Sync) {
        file->display({});
        speed->clear();
    }
}
void Window::startScan() {
    for (auto row : rows) {
        if (row->source.edit->text().trimmed().isEmpty() ||
            row->target.edit->text().trimmed().isEmpty()) {
            warn(t("warn_empty"));
            return;
        }
    }
    invalidate();
    try {
        engine->scan_paths(paths());
        started();
    } catch (const std::exception &e) {
        warn(QString::fromUtf8(e.what()));
    }
}
void Window::started() {
    auto phase = engine->phase();
    if (phase == Phase::Scan) {
        auto message = t("scanning");
        message.replace(message.indexOf("{}"), 2, "1");
        status->display(message.replace("{}", QString::number(rows.size())));
    } else if (phase != Phase::Refresh)
        status->display(t("start_sync"));
    if (phase == Phase::Sync) {
        progress->setRange(0, qMax(int(engine->count()), 1));
        progress->setValue(0);
        speed->setText("0 B/s");
    } else if (phase != Phase::Refresh)
        progress->setRange(0, 0);
    controls();
    timer.start();
}
void Window::poll() {
    if (prompt)
        return; // A nested message loop must not open another confirmation.
    auto phase = engine->phase();
    auto update = engine->poll();
    if (!update.status.empty())
        status->display(qs(update.status));
    if (!update.finished) {
        if (phase == Phase::Sync) {
            progress->setRange(0, qMax(int(update.total), 1));
            progress->setValue(int(update.done));
            file->display(qs(update.name));
            speed->setText(qs(update.speed));
        }
        return;
    }
    timer.stop();
    if (closing) {
        QApplication::quit();
        return;
    }
    controls();
    progress->setRange(0, 100);
    progress->setValue(update.stopped || (phase == Phase::Scan && !update.error.empty()) ? 0 : 100);
    if (update.stopped)
        return;
    if (!update.error.empty()) {
        warn(qs(update.error));
        return;
    }
    if (update.replace_tree) {
        if (phase == Phase::Scan) {
            scanned = true;
            auto pairs = engine->paths();
            for (size_t i = 0; i < pairs.size(); ++i)
                rows[qsizetype(i)]->load(pairs[i]);
        }
        model->replace(engine->take_nodes(), engine->count(), phase != Phase::Scan);
    }
    if (phase == Phase::Sync) {
        QMessageBox::information(this, t("done_title"), t("sync_done_msg"));
    } else if (!update.confirmation.empty()) {
        auto reply = QMessageBox::question(this, t("sync_confirm_title"), qs(update.confirmation),
                                           QMessageBox::Yes | QMessageBox::No, QMessageBox::No);
        if (reply == QMessageBox::Yes && !closing) {
            try {
                engine->confirm();
                started();
            } catch (const std::exception &e) {
                warn(QString::fromUtf8(e.what()));
            }
        }
    }
}
void Window::contextMenu(QPoint point) {
    auto idx = view->indexAt(point);
    if (!idx.isValid())
        return;
    auto &n = model->node(idx);
    if (!n.more.empty())
        return;
    view->setCurrentIndex(idx);
    // Capture values before QMenu::exec starts its nested event loop.
    auto group = n.group;
    auto rel = qs(n.rel), path = qs(n.path), state = qs(n.status);
    bool folder = n.folder;
    QFileInfo info(path);
    QMenu menu(this);
    menu.setStyleSheet(menuStyle);
    auto open = menu.addAction(t(info.isDir() ? "open_folder" : "open_file"));
    auto location = menu.addAction(t("open_location"));
    open->setEnabled(info.exists());
    location->setEnabled(info.exists());
    menu.addSeparator();
    auto local = menu.addAction(t("ignore_item"));
    auto global = menu.addAction(t("ignore_global"));
    global->setEnabled(!rel.isEmpty() && !busy() && !closing);
    local->setEnabled(global->isEnabled() && state != "IGNORED" && state != "IGNORED_DIR");
    auto selected = menu.exec(view->viewport()->mapToGlobal(point));
    if (!selected || closing)
        return;
    if (selected == local || selected == global) {
        try {
            engine->ignore(group, rs(rel), folder, selected == global);
            started();
        } catch (const std::exception &e) {
            warn(t("ignore_error").replace("{}", QString::fromUtf8(e.what())));
        }
    } else {
        bool ok = false;
        if (QFileInfo::exists(path)) {
#ifdef Q_OS_WIN
            if (selected == location)
                ok = QProcess::startDetached("explorer.exe",
                                             {"/select,", QDir::toNativeSeparators(path)});
            else
#endif
                ok = QDesktopServices::openUrl(
                    QUrl::fromLocalFile(selected == location ? info.absolutePath() : path));
        }
        if (!ok)
            warn(t("open_error").replace("{}", path));
    }
}
bool Window::event(QEvent *e) {
#ifdef Q_OS_WIN
    // QTBUG-142163: recompute the non-client frame before applying scaled geometry.
    if (e->type() == QEvent::DevicePixelRatioChange && dpr != devicePixelRatioF()) {
        dpr = devicePixelRatioF();
        if (windowHandle() && QApplication::platformName() == "windows")
            SetWindowPos(reinterpret_cast<HWND>(winId()), nullptr, 0, 0, 0, 0,
                         SWP_FRAMECHANGED | SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER |
                             SWP_NOOWNERZORDER);
    }
#endif
    return QMainWindow::event(e);
}
void Window::closeEvent(QCloseEvent *e) {
    if (prompt || closing) {
        e->ignore();
        return;
    }
    if (!busy()) {
        closing = true;
        e->accept();
        return;
    }
    e->ignore();
    prompt = true;
    auto reply = QMessageBox::question(this, t("busy_close_title"), t("busy_close"),
                                       QMessageBox::Yes | QMessageBox::No, QMessageBox::No);
    prompt = false;
    if (reply != QMessageBox::Yes)
        return;
    closing = true;
    engine->cancel();
    hide();
}
std::int32_t run() {
    int argc = 1;
    char name[] = "DataSynchronizer";
    char *argv[] = {name, nullptr};
    QApplication app(argc, argv);
    if (QString::fromLatin1(qVersion()) != "6.12.0") {
        QMessageBox::critical(nullptr, "DataSynchronizer", "Qt 6.12.0 is required.");
        return 1;
    }
    Window window(QApplication::applicationDirPath());
    window.show();
    return app.exec();
}
#ifdef DS_UI_TESTS
#include "verify.inc"
#endif
} // namespace ds
