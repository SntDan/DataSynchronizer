// Compiled only for --features ui-tests. Render real Qt widgets without mapping windows.
void verify_ui(rust::Str output) {
    auto check = [](bool ok, const char *msg) {
        if (!ok)
            throw std::runtime_error(msg);
    };
    int argc = 1;
    char name[] = "DataSynchronizer";
    char *argv[] = {name, nullptr};
    QApplication app(argc, argv);
    app.setQuitOnLastWindowClosed(false);
    QTemporaryDir temp;
    check(temp.isValid(), "Temporary directory unavailable");
    QDir out(qs(output));
    check(out.mkpath("."), "Output directory unavailable");
    Window w(temp.path());
    w.setAttribute(Qt::WA_DontShowOnScreen);
    w.show();
    auto render = [&](QWidget &widget, const QString &name) {
        app.processEvents();
        widget.layout()->activate();
        check(widget.grab().save(out.filePath(name + ".png")), "Could not render Qt Widgets");
    };
    check(w.engine->startup_error().empty(), "Startup failed");
    auto row = w.rows.first();
    render(w, "empty");
    check(w.settings->mapTo(&w, QPoint()).x() == row->target.button->mapTo(&w, QPoint()).x(),
          "Toolbar alignment");
    check(w.scan->size() == QSize(200, 40) && w.progress->size() == QSize(260, 10), "Action sizes");
    check(!w.sync->isEnabled() && w.view->indentation() == 18, "Initial state");
    const QString src = temp.filePath("DataSynchronizer_Source"),
                  dst = temp.filePath("DataSynchronizer_Target");
    auto write = [&](const QString &base, const QString &rel, int size) {
        auto path = base + "/" + rel;
        check(QDir().mkpath(QFileInfo(path).path()), "Create fixture folder");
        QFile f(path);
        check(f.open(QIODevice::WriteOnly) && f.resize(size), "Write fixture");
    };
    write(src, "Work/NewModule/docs/new_source_only_01.txt", 277);
    write(src, "Work/NewModule/docs/new_source_only_02.txt", 477);
    write(src, "Incoming/NewDocuments/new_source_only_01.md", 277);
    write(src, "Incoming/NewDocuments/new_source_only_02.md", 477);
    write(src, "new_source_only_01.txt", 277);
    auto modified = [&](const QString &rel, int size) {
        write(src, rel, size);
        write(dst, rel, 100);
    };
    modified("modified_01.txt", 196);
    modified("Documents/Policies/modified_01.txt", 196);
    modified("Documents/Guides/user_guide_01.md", 250);
    modified("Documents/Guides/user_guide_02.md", 433);
    modified("Work/ZArchive/2025/Q1/Project/Reports/change01.txt", 120);
    modified("Work/ZArchive/2025/Q1/Project/Reports/change02.txt", 130);
    for (int i = 0; i < 7; ++i) {
        auto rel = (i < 2 ? QString("RetiredProject/Backups/") : QString()) +
                   QString("extra_target_only_0%1.txt").arg(i + 1);
        write(dst, rel, 224 + i * 144);
    }
    row->source.edit->setText(src);
    row->target.edit->setText(dst);
    auto wait = [&] {
        QElapsedTimer clock;
        clock.start();
        while (w.busy()) {
            check(clock.elapsed() < 10000, "UI task timed out");
            w.poll();
            QThread::msleep(5);
        }
        app.processEvents();
    };
    w.engine->settings(false, false, true);
    w.translate();
    w.startScan();
    check(w.busy() && !w.groups->isEnabled() && !w.stop->isHidden(), "Busy state");
    wait();
    check(w.engine->count() == 20 && w.sync->isEnabled() && w.model->rowCount() == 1, "Scan results");
    w.view->doItemsLayout();
    w.view->verticalScrollBar()->setValue(9);
    render(w, "results");
    check(w.status->text().contains("New: 5, Modified: 6, Extra: 9"), "Counts");
    w.engine->settings(true, false, true);
    w.translate();
    w.status->display(qs(w.engine->summary()));
    render(w, "zh");
    QDialog dialog(&w);
    w.setupSettings(dialog);
    dialog.setAttribute(Qt::WA_DontShowOnScreen);
    dialog.show();
    render(dialog, "settings");
    dialog.hide();
    check(w.settings->text() == "设置" && dialog.windowTitle() == "设置", "Translations");
    w.file->setFixedWidth(130);
    w.file->display(QString(200, 'a'));
    check(w.file->elided().endsWith("..."), "Filename overflow");
    for (int i = 0; i < 17; i++)
        write(src, QString("bulk/new%1.txt").arg(i), i);
    w.startScan();
    wait();
    auto group = w.model->index(0, 0);
    QModelIndex bulk;
    for (int i = 0; i < w.model->rowCount(group); ++i) {
        auto idx = w.model->index(i, 0, group);
        if (qs(w.model->node(idx).rel) == "bulk")
            bulk = idx;
    }
    check(bulk.isValid(), "Bulk directory");
    check(w.model->rowCount(bulk) == 11, "Pagination");
    w.model->expandMore(w.model->index(10, 0, bulk));
    check(w.model->rowCount(bulk) == 17, "Show All");
    auto selected = w.model->index(12, 0, bulk);
    w.view->setCurrentIndex(selected);
    auto rel = qs(w.model->node(selected).rel);
    w.engine->ignore(0, rs(rel), false, false);
    w.started();
    wait();
    check(w.view->currentIndex().isValid() && qs(w.model->node(w.view->currentIndex()).rel) == rel &&
              qs(w.model->node(w.view->currentIndex()).status) == "IGNORED",
          "Selection after ignore");
    row->target.edit->clear();
    check(w.model->rowCount() == 0 && !w.sync->isEnabled(), "Path edit invalidation");
    QFile info(out.filePath("qt.txt"));
    check(info.open(QIODevice::WriteOnly), "Open UI test log");
    QTextStream(&info) << qVersion() << " " << app.style()->name() << " " << w.devicePixelRatioF() << " "
                       << w.width() << "x" << w.height();
}
