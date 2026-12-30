#include "ductus-qt/cpp/uitest.h"
#include "ductus-qt/cpp/inkcanvas.h"
#include "ductus-qt/cpp/rustconv.h"
#include "ductus-qt/src/ffi.cxxqt.h"

#include <QClipboard>
#include <QCoreApplication>
#include <QCursor>
#include <QGuiApplication>
#include <QImage>
#include <QDir>
#include <QFile>
#include <QRegularExpression>
#include <QFileInfo>
#include <QKeyEvent>
#include <QKeySequence>
#include <QPointingDevice>
#include <QQmlEngine>
#include <QQuickItem>
#include <QQuickWindow>
#include <QTest>
// The GUI helpers need QT_GUI_LIB, which this build doesn't define.
#include <QtTest/qtest_gui.h>
#include <QTimer>
#include <private/qhighdpiscaling_p.h>
#include <qpa/qwindowsysteminterface.h>

#include <cstdio>

using namespace Qt::StringLiterals;

namespace {

// Never freed: Qt keeps the registered device for the application's lifetime.
const QPointingDevice *stylus(QPointingDevice::PointerType type)
{
    auto make = [](qint64 id, QPointingDevice::PointerType pointer) {
        using Cap = QInputDevice::Capability;
        auto *device = new QPointingDevice(
            u"Test Stylus"_s, id, QInputDevice::DeviceType::Stylus, pointer,
            Cap::Position | Cap::Pressure | Cap::XTilt | Cap::YTilt | Cap::Hover, 1, 3,
            QString(), QPointingDeviceUniqueId::fromNumericId(id));
        QWindowSystemInterface::registerInputDevice(device);
        return device;
    };
    static const QPointingDevice *pen = make(4201, QPointingDevice::PointerType::Pen);
    static const QPointingDevice *eraser = make(4202, QPointingDevice::PointerType::Eraser);
    return type == QPointingDevice::PointerType::Eraser ? eraser : pen;
}

// Laptops report their mouse this way.
const QPointingDevice *touchpad()
{
    static const QPointingDevice *device = [] {
        auto *d = new QPointingDevice(u"Test Touchpad"_s, 4203,
                                      QInputDevice::DeviceType::TouchPad,
                                      QPointingDevice::PointerType::Generic,
                                      QInputDevice::Capability::Position, 1, 3);
        QWindowSystemInterface::registerInputDevice(d);
        return d;
    }();
    return device;
}

QPointingDevice *touchscreen()
{
    static QPointingDevice *device = QTest::createTouchDevice();
    return device;
}

// `button=1` or `button=2`: the first or second side button, as this platform's pen reports it.
Qt::MouseButtons sideButton(const QString &arg)
{
    // Of the buttons the canvas takes for one, the pen sends one.
    auto lowest = [](Qt::MouseButtons buttons) {
        const int bits = buttons.toInt();
        return Qt::MouseButtons(bits & -bits);
    };
    return arg == u"button=1"   ? lowest(firstPenButton())
           : arg == u"button=2" ? lowest(secondPenButton())
                                : Qt::MouseButtons();
}

QPointF parsePoint(const QString &token)
{
    const QStringList xy = token.split(u',');
    return xy.size() == 2 ? QPointF(xy[0].toDouble(), xy[1].toDouble()) : QPointF();
}

QList<QPointF> densify(const QList<QPointF> &corners, qreal step = 4)
{
    QList<QPointF> out;
    for (qsizetype i = 0; i + 1 < corners.size(); ++i) {
        const QPointF a = corners[i];
        const QPointF b = corners[i + 1];
        const int n = qMax(1, qCeil(QLineF(a, b).length() / step));
        for (int k = 0; k < n; ++k)
            out.append(a + (b - a) * (qreal(k) / n));
    }
    if (!corners.isEmpty())
        out.append(corners.last());
    return out;
}

class Runner
{
public:
    Runner(QQuickWindow *window, QString shotDir)
        : m_window(window)
        , m_shotDir(std::move(shotDir))
    {
    }

    bool run(const QString &line)
    {
        QStringList args = line.split(u' ', Qt::SkipEmptyParts);
        if (args.isEmpty() || args.first().startsWith(u'#'))
            return true;
        const QString cmd = args.takeFirst();
        const QString rest = line.section(u' ', 1).trimmed();
        // Of `cmd A | B`.
        const QString left = rest.section(u'|', 0, 0).trimmed();
        const QString right = rest.section(u'|', 1).trimmed();
        std::fprintf(stderr, "[uitest] %s\n", qPrintable(line));

        if (cmd == u"wait") {
            QTest::qWait(args.value(0).toInt());
        } else if (cmd == u"size") {
            m_window->resize(args.value(0).toInt(), args.value(1).toInt());
            QTest::qWait(200);
        } else if (cmd == u"pen" || cmd == u"eraser") {
            stroke(cmd == u"eraser" ? QPointingDevice::PointerType::Eraser
                                    : QPointingDevice::PointerType::Pen,
                   args);
        } else if (cmd == u"hover" || cmd == u"pen-click") {
            // `hover [eraser] [button=1|2] x,y`: the pen in the air there, maybe with a side button
            // held or the eraser end down; `pen-click button=1|2 x,y` clicks the side button there.
            hover(args, cmd == u"pen-click");
        } else if (cmd == u"deactivate") {
            // Another app's window takes the focus.
            QWindowSystemInterface::handleFocusWindowChanged(nullptr, Qt::ActiveWindowFocusReason);
            QWindowSystemInterface::flushWindowSystemEvents();
            QTest::qWait(30);
        } else if (cmd == u"expect-active") {
            const bool want = args.value(0) != u"false";
            if (!waitFor([&] { return m_window->isActive() == want; }, 1000))
                return fail(want ? u"window is not active"_s : u"window is active"_s);
        } else if (cmd == u"pen-out") {
            QWindowSystemInterface::handleTabletEnterLeaveProximityEvent(
                m_window, m_time += 5, stylus(QPointingDevice::PointerType::Pen), false);
            QWindowSystemInterface::flushWindowSystemEvents();
            QTest::qWait(30);
        } else if (cmd == u"click") {
            QTest::mouseClick(m_window, Qt::LeftButton, {}, parsePoint(args.value(0)).toPoint());
        } else if (cmd == u"drag-item" || cmd == u"touchpad-drag-item") {
            // `drag-item A | B`: the mouse from item A's middle to item B's.
            QQuickItem *from = nullptr;
            QQuickItem *to = nullptr;
            // The list may still be catching up with a new row.
            waitFor([&] {
                from = findItem(m_window->contentItem(), left);
                to = findItem(m_window->contentItem(), right);
                return from && to;
            }, 2000);
            if (!from || !to)
                return fail(u"drag-item: no such items in "_s + rest);
            const QPoint a = middle(from).toPoint();
            const QPoint b = middle(to).toPoint();
            if (cmd == u"touchpad-drag-item")
                touchpadDrag(a, b);
            else
                mouseDrag(a, b);
        } else if (cmd == u"mouse") {
            // `mouse x,y x,y`: a left-button drag between two window points.
            mouseDrag(parsePoint(args.value(0)).toPoint(), parsePoint(args.value(1)).toPoint());
        } else if (cmd == u"click-item" || cmd == u"right-click-item" || cmd == u"ctrl-click-item") {
            const Qt::MouseButton button = cmd == u"right-click-item" ? Qt::RightButton : Qt::LeftButton;
            if (!clickItem(rest, button, cmd == u"ctrl-click-item" ? Qt::ControlModifier : Qt::NoModifier))
                return fail(u"no visible item named "_s + rest);
        } else if (cmd == u"pen-tap") {
            QQuickItem *item = findItem(m_window->contentItem(), rest);
            if (!item)
                return fail(u"no visible item named "_s + rest);
            const QPointF at = middle(item);
            const auto *pen = stylus(QPointingDevice::PointerType::Pen);
            tablet(QEvent::TabletMove, pen, at, 0, Qt::NoButton);
            QTest::qWait(30);
            tablet(QEvent::TabletPress, pen, at, 0.5, Qt::LeftButton);
            QTest::qWait(30);
            tablet(QEvent::TabletRelease, pen, at, 0, Qt::LeftButton);
            QTest::qWait(80);
        } else if (cmd == u"type") {
            // A field that just appeared may get focus a moment later.
            waitFor([&] {
                const QQuickItem *focus = m_window->activeFocusItem();
                return focus && (focus->flags() & QQuickItem::ItemAcceptsInputMethod);
            }, 2000);
            // QTest::keyClicks only exists for widgets.
            for (const QChar c : rest) {
                const int key = c == u' ' ? Qt::Key_Space : 0;
                QKeyEvent press(QEvent::KeyPress, key, Qt::NoModifier, QString(c));
                QKeyEvent release(QEvent::KeyRelease, key, Qt::NoModifier, QString(c));
                QCoreApplication::sendEvent(m_window, &press);
                QCoreApplication::sendEvent(m_window, &release);
            }
            QTest::qWait(50);
        } else if (cmd == u"expect-file" || cmd == u"expect-no-file") {
            const QString path = inLibrary(rest);
            const bool want = cmd == u"expect-file";
            // Autosave runs shortly after edits.
            if (!waitFor([&] { return QFileInfo::exists(path) == want; }, 10000))
                return fail((want ? u"missing file "_s : u"unexpected file "_s) + path);
        } else if (cmd == u"expect-in-file" || cmd == u"expect-not-in-file") {
            const QString path = inLibrary(left);
            const bool want = cmd == u"expect-in-file";
            auto contains = [&] {
                QFile file(path);
                return file.open(QIODevice::ReadOnly) && QString::fromUtf8(file.readAll()).contains(right);
            };
            if (!waitFor([&] { return contains() == want; }, 10000))
                return fail(path + (want ? u" doesn't contain "_s : u" contains "_s) + right);
        } else if (cmd == u"expect-pdf-text") {
            const QString path = inLibrary(left);
            const rust::String found = pdf_text(path.toStdString());
            const QString all = toQ(found);
            if (!all.contains(right))
                return fail(path + u" has no text "_s + right + u" (found: "_s + all.left(200) + u')');
        } else if (cmd == u"export-folder") {
            // `export-folder FOLDER | FILE`, past the file dialog like export-pdf.
            const QString root = inLibrary({});
            bool ok = false;
            QMetaObject::invokeMethod(controller(), "exportFolder", Q_RETURN_ARG(bool, ok),
                                      Q_ARG(QString, left),
                                      Q_ARG(QString, root + right));
            if (!ok)
                return fail(u"export-folder failed"_s);
        } else if (cmd == u"expect-pdf-pages") {
            // Counts page objects: enough for files Ductus wrote itself.
            QString path = inLibrary(left);
            // `folder/*.pdf` is the newest of them.
            if (const QFileInfo info(path); info.fileName().contains(u'*'))
                path = info.path() + u'/'
                    + info.dir().entryList({info.fileName()}, QDir::Files, QDir::Time).value(0);
            const int expected = right.toInt();
            int pages = -1;
            for (int tries = 0; tries < 50 && pages != expected; ++tries) {
                if (tries > 0)
                    QTest::qWait(200);
                QFile file(path);
                if (!file.open(QIODevice::ReadOnly))
                    continue;
                static const QRegularExpression page(u"/Type\\s*/Page(?![s\\w])"_s);
                const QString text = QString::fromLatin1(file.readAll());
                pages = int(text.count(page));
                // A page written on is in the file twice; the page tree Ductus writes has the count.
                static const QRegularExpression tree(
                    u"/Type\\s*/Pages\\s*/Kids\\s*\\[[^\\]]*\\]\\s*/Count (\\d+)"_s);
                for (const auto &m : tree.globalMatch(text))
                    pages = m.captured(1).toInt();
            }
            if (pages != expected)
                return fail(u"%1 has %2 pages, expected %3"_s.arg(path).arg(pages).arg(expected));
        } else if (cmd == u"copy-file") {
            // Replaces DST the way sync tools do: write elsewhere, then rename over it.
            const QString root = inLibrary({});
            const QString src = root + left;
            const QString dst = root + right;
            const QString tmp = dst + u".synctmp"_s;
            QFile::remove(tmp);
            if (!QFile::copy(src, tmp) || !QFile::rename(tmp, dst + u".x"_s)
                || (QFile::exists(dst) && !QFile::remove(dst))
                || !QFile::rename(dst + u".x"_s, dst))
                return fail(u"could not copy "_s + src + u" to "_s + dst);
            QTest::qWait(100);
        } else if (cmd == u"block-file" || cmd == u"unblock-file") {
            // `block-file PATH`: a folder takes the file's place, so saving it fails for anyone.
            const QString path = inLibrary(rest);
            const QString aside = path + u".aside"_s;
            const bool ok = cmd == u"block-file" ? QFile::rename(path, aside) && QDir().mkdir(path)
                                                 : QDir().rmdir(path) && QFile::rename(aside, path);
            if (!ok)
                return fail(cmd + u": "_s + rest);
            QTest::qWait(100);
        } else if (cmd == u"expect-clipboard") {
            const QString text = QGuiApplication::clipboard()->text();
            if (text != rest)
                return fail(u"the clipboard holds \"%1\""_s.arg(text));
        } else if (cmd == u"clipboard-image") {
            const QImage image(rest);
            if (image.isNull())
                return fail(u"cannot read "_s + rest);
            QGuiApplication::clipboard()->setImage(image);
            QTest::qWait(100);
        } else if (cmd == u"setenv") {
            qputenv(args.value(0).toUtf8(), rest.section(u' ', 1).toUtf8());
        } else if (cmd == u"put-file") {
            const QString src = left;
            const QString dst = inLibrary(right);
            QDir().mkpath(QFileInfo(dst).absolutePath());
            if (!QFile::copy(src, dst))
                return fail(u"could not copy "_s + src + u" to "_s + dst);
            QTest::qWait(100);
        } else if (cmd == u"open-file") {
            // As the command line or a file manager hands it over.
            QMetaObject::invokeMethod(controller(), "openRequested",
                                      Q_ARG(QString, QFileInfo(rest).absoluteFilePath()));
            QTest::qWait(100);
        } else if (cmd == u"import-pdf" || cmd == u"export-pdf") {
            // File dialogs can't be scripted, so these call the controller directly.
            QString result;
            bool ok = false;
            if (cmd == u"import-pdf" && args.value(0) == u"printout") {
                QQuickItem *canvas = findItem(m_window->contentItem(), u"canvas"_s);
                const QString file = QFileInfo(rest.section(u' ', 1)).absoluteFilePath();
                if (canvas)
                    QMetaObject::invokeMethod(canvas, "insertPdfFile", Q_RETURN_ARG(bool, ok), Q_ARG(QString, file));
            } else if (cmd == u"import-pdf" && args.value(0) == u"between") {
                QQuickItem *canvas = findItem(m_window->contentItem(), u"canvas"_s);
                const QString file = QFileInfo(rest.section(u' ', 1)).absoluteFilePath();
                if (canvas)
                    QMetaObject::invokeMethod(controller(), "insertPdfPages", Q_RETURN_ARG(bool, ok),
                                              Q_ARG(InkCanvas *, qobject_cast<InkCanvas *>(canvas)), Q_ARG(QString, file),
                                              Q_ARG(int, canvas->property("currentSheet").toInt()));
            } else if (cmd == u"import-pdf") {
                const bool annotate = args.value(0) == u"annotate";
                const QString file = QFileInfo(rest.section(u' ', 1)).absoluteFilePath();
                QString folder;
                QMetaObject::invokeMethod(controller(), "defaultPageFolder", Q_RETURN_ARG(QString, folder));
                QMetaObject::invokeMethod(controller(), "importPdf", Q_RETURN_ARG(QString, result),
                                          Q_ARG(QString, file), Q_ARG(bool, annotate), Q_ARG(QString, folder));
                ok = !result.isEmpty();
            } else {
                const QString file = inLibrary(rest);
                QMetaObject::invokeMethod(controller(), "exportPdf", Q_RETURN_ARG(bool, ok),
                                          Q_ARG(QString, file));
            }
            if (!ok)
                return fail(cmd + u" failed"_s);
            QTest::qWait(300);
        } else if (cmd == u"import-notes") {
            // Read on a worker thread: waits until it asks where to save.
            const QString file = QFileInfo(rest).absoluteFilePath();
            QMetaObject::invokeMethod(controller(), "importNotes", Q_ARG(QString, file));
            if (!waitFor([&] { return !controller()->property("importing").toBool(); }, 30000))
                return fail(u"import-notes timed out"_s);
            QTest::qWait(300);
        } else if (cmd == u"print-pdf") {
            bool ok = false;
            const QString file = inLibrary(rest);
            QMetaObject::invokeMethod(controller(), "printToFile", Q_RETURN_ARG(bool, ok), Q_ARG(QString, file));
            if (!ok)
                return fail(u"printing failed"_s);
        } else if (cmd == u"export-picture") {
            bool ok = false;
            QMetaObject::invokeMethod(controller(), "exportPicture", Q_RETURN_ARG(bool, ok),
                                      Q_ARG(QString, inLibrary(rest.section(u' ', 1))), Q_ARG(int, args.value(0).toInt()));
            if (!ok)
                return fail(u"exporting the picture failed"_s);
        } else if (cmd == u"expect-picture") {
            // `expect-picture FILE | WIDTH HEIGHT`: at least this large, and not empty.
            const QImage image = left == u"clipboard" ? QGuiApplication::clipboard()->image() : QImage(inLibrary(left));
            if (image.width() < right.section(u' ', 0, 0).toInt() || image.height() < right.section(u' ', 1).toInt())
                return fail(u"the picture is %1 x %2"_s.arg(image.width()).arg(image.height()));
            bool varied = false;
            for (int y = 0; y < image.height() && !varied; ++y)
                for (int x = 0; x < image.width() && !varied; ++x)
                    varied = image.pixel(x, y) != image.pixel(0, 0);
            if (!varied)
                return fail(u"the picture is empty"_s);
        } else if (cmd == u"expect-cursor") {
            const QCursor *cursor = QGuiApplication::overrideCursor();
            const QString actual = cursor && cursor->shape() == Qt::BlankCursor ? u"hidden"_s
                                                                                : u"shown"_s;
            if (actual != rest)
                return fail(u"cursor is "_s + actual);
        } else if (cmd == u"wait-prop") {
            // `wait-prop MS name property value`: for work that takes longer on slow machines.
            if (const QString wrong = propertyIsnt(rest.section(u' ', 1), args.value(0).toInt()); !wrong.isEmpty())
                return fail(wrong);
        } else if (cmd == u"expect-prop") {
            // Waits a while for it: a list adds a new row's item with its next frame, and work such
            // as a screenshot or a PDF printout finishes later.
            if (const QString wrong = propertyIsnt(rest, 3000); !wrong.isEmpty())
                return fail(wrong);
        } else if (cmd == u"shot") {
            // `shot name`: a screenshot for looking at, in the shots folder.
            QTest::qWait(50);
            QDir().mkpath(m_shotDir);
            m_window->grabWindow().save(m_shotDir + u'/' + rest + u".png"_s);
        } else if (cmd == u"expect-hidden") {
            if (findItem(m_window->contentItem(), rest))
                return fail(rest + u" is visible"_s);
        } else if (cmd == u"expect-shown") {
            // All of it: inside the window and every list or bar it lies in.
            QString cut;
            const bool ok = waitFor([&] {
                const QQuickItem *item = findItem(m_window->contentItem(), rest);
                cut = item ? cutOff(item) : u"no visible item"_s;
                return cut.isEmpty();
            }, 2000);
            if (!ok)
                return fail(rest + u" isn't shown whole: "_s + cut);
        } else if (cmd == u"expect-apart") {
            const auto area = [&](const QString &name) {
                const QQuickItem *item = findItem(m_window->contentItem(), name);
                return item ? item->mapRectToScene(item->boundingRect()) : QRectF();
            };
            if (!waitFor([&] { return !area(left).isEmpty() && !area(right).isEmpty() && !area(left).intersects(area(right)); }, 2000))
                return fail(left + u" and "_s + right + u" cover each other, or one is missing"_s);
        } else if (cmd == u"expect-text") {
            const QString name = args.value(0);
            const QString text = rest.section(u' ', 1);
            // Lists create their rows a frame or two later.
            QString actual;
            const bool ok = waitFor([&] {
                const QQuickItem *item = findItem(m_window->contentItem(), name);
                actual = item ? item->property("text").toString() : QString();
                return actual.contains(text);
            }, 2000);
            if (!ok)
                return fail(u"%1 shows \"%2\", expected \"%3\""_s.arg(name, actual, text));
        } else if (cmd == u"touch") {
            touchDrag(args);
        } else if (cmd == u"pinch") {
            pinch(parsePoint(args.value(0)), args.value(1).toDouble(), args.value(2).toDouble());
        } else if (cmd == u"turn") {
            turn(parsePoint(args.value(0)), args.value(1).toDouble(), args.value(2).toDouble());
        } else if (cmd == u"key") {
            // As a keyboard reports it.
            if (args.value(0) == u"Shift+Tab")
                QTest::keyClick(m_window, Qt::Key_Backtab, Qt::ShiftModifier);
            else
                QTest::keySequence(m_window, QKeySequence::fromString(args.value(0)));
        } else {
            return fail(u"unknown command "_s + cmd);
        }
        return true;
    }

private:
    static QString inLibrary(const QString &path)
    {
        return qEnvironmentVariable("DUCTUS_LIBRARY") + u'/' + path;
    }

    /// Whether it comes true within `ms`.
    template <typename Condition>
    static bool waitFor(Condition condition, int ms)
    {
        return QTest::qWaitFor([&]() -> bool { return condition(); }, ms);
    }

    /// What is wrong when `name property value` doesn't come true within `ms`, else nothing.
    QString propertyIsnt(const QString &wanted, int ms)
    {
        const QString name = wanted.section(u' ', 0, 0);
        const QString property = wanted.section(u' ', 1, 1);
        const QString expected = wanted.section(u' ', 2);
        QString actual;
        const bool ok = waitFor([&] {
            const QQuickItem *item = findItem(m_window->contentItem(), name);
            actual = item ? item->property(property.toUtf8().constData()).toString() : u"(no item)"_s;
            return actual == expected;
        }, ms);
        return ok ? QString() : u"%1.%2 is %3, expected %4"_s.arg(name, property, actual, expected);
    }

    /// What cuts the item off, or nothing.
    QString cutOff(const QQuickItem *item) const
    {
        const auto text = [](const QRectF &r) {
            return u"%1,%2 %3x%4"_s.arg(r.x()).arg(r.y()).arg(r.width()).arg(r.height());
        };
        const QRectF rect = item->mapRectToScene(item->boundingRect());
        const auto beyond = [&](const QRectF &room) { return !room.adjusted(-1, -1, 1, 1).contains(rect); };
        if (beyond(QRectF(QPointF(0, 0), m_window->contentItem()->size())))
            return text(rect) + u" beyond the window"_s;
        for (const QQuickItem *in = item->parentItem(); in; in = in->parentItem()) {
            const QRectF room = in->mapRectToScene(QRectF(0, 0, in->width(), in->height()));
            if (in->clip() && beyond(room))
                return text(rect) + u" beyond "_s + in->objectName() + u' ' + text(room);
        }
        return {};
    }

    static QPointF middle(const QQuickItem *item)
    {
        return item->mapToScene(QPointF(item->width() / 2, item->height() / 2));
    }

    bool fail(const QString &message)
    {
        std::fprintf(stderr, "[uitest] ERROR: %s\n", qPrintable(message));
        QDir().mkpath(m_shotDir);
        m_window->grabWindow().save(m_shotDir + u"/failure.png"_s);
        return false;
    }

    QObject *controller()
    {
        return qmlEngine(m_window)->singletonInstance<QObject *>(u"Ductus"_s,
                                                                 u"AppController"_s);
    }

    void mouseDrag(QPoint a, QPoint b)
    {
        QTest::mouseMove(m_window, a);
        QTest::mousePress(m_window, Qt::LeftButton, {}, a);
        for (int i = 1; i <= 20; ++i)
            QTest::mouseMove(m_window, a + (b - a) * i / 20, 15);
        QTest::mouseRelease(m_window, Qt::LeftButton, {}, b);
        QTest::qWait(100);
    }

    void touchpadDrag(QPoint a, QPoint b)
    {
        auto send = [this](QPointF pos, Qt::MouseButtons buttons, Qt::MouseButton button, QEvent::Type type) {
            QWindowSystemInterface::handleMouseEvent(m_window, m_time += 15, touchpad(),
                                                     QHighDpi::toNativeLocalPosition(pos, m_window),
                                                     QHighDpi::toNativeGlobalPosition(m_window->mapToGlobal(pos), m_window),
                                                     buttons, button, type);
            QWindowSystemInterface::flushWindowSystemEvents();
        };
        send(a, Qt::LeftButton, Qt::LeftButton, QEvent::MouseButtonPress);
        for (int i = 1; i <= 20; ++i) {
            send(a + QPointF(b - a) * i / 20, Qt::LeftButton, Qt::NoButton, QEvent::MouseMove);
            QTest::qWait(15);
        }
        send(b, Qt::NoButton, Qt::LeftButton, QEvent::MouseButtonRelease);
        QTest::qWait(100);
    }

    // Through the platform input path, as a real tablet's events arrive.
    void tablet(QEvent::Type type, const QPointingDevice *device, QPointF pos, qreal pressure,
                Qt::MouseButtons held)
    {
        const Qt::MouseButtons buttons = type == QEvent::TabletRelease ? Qt::NoButton : held;
        // Platforms report native pixels; Qt scales them, as on a 150% Windows screen.
        QWindowSystemInterface::handleTabletEvent(m_window, m_time += 5, device,
                                                  QHighDpi::toNativeLocalPosition(pos, m_window),
                                                  QHighDpi::toNativeGlobalPosition(m_window->mapToGlobal(pos), m_window),
                                                  buttons, pressure,
                                                  0, 0, 0, 0, 0, Qt::NoModifier);
        QWindowSystemInterface::flushWindowSystemEvents();
    }

    // `pen [p=0.2-1.0] [button=1|2] x,y x,y ...`: a stroke with a pressure ramp, maybe with the first
    // or second side button held, sent as this platform's pen reports it.
    void stroke(QPointingDevice::PointerType type, const QStringList &args)
    {
        qreal p0 = 0.8, p1 = 0.8;
        Qt::MouseButtons held = Qt::LeftButton;
        QList<QPointF> corners;
        for (const QString &arg : args) {
            if (const Qt::MouseButtons button = sideButton(arg)) {
                held |= button;
            } else if (arg.startsWith(u"p=")) {
                const QStringList range = arg.mid(2).split(u'-');
                p0 = range.value(0).toDouble();
                p1 = range.size() > 1 ? range.value(1).toDouble() : p0;
            } else {
                corners.append(parsePoint(arg));
            }
        }
        const QList<QPointF> points = densify(corners);
        if (points.isEmpty())
            return;
        const auto *device = stylus(type);
        tablet(QEvent::TabletPress, device, points.first(), p0, held);
        for (qsizetype i = 1; i < points.size(); ++i) {
            const qreal f = qreal(i) / qMax<qsizetype>(1, points.size() - 1);
            tablet(QEvent::TabletMove, device, points[i], p0 + (p1 - p0) * f, held);
            if (i % 4 == 0)
                QTest::qWait(8);
        }
        tablet(QEvent::TabletRelease, device, points.last(), 0, held);
        QTest::qWait(30);
    }

    void hover(const QStringList &args, bool click)
    {
        auto type = QPointingDevice::PointerType::Pen;
        Qt::MouseButtons held;
        QPointF at;
        for (const QString &arg : args) {
            if (arg == u"eraser")
                type = QPointingDevice::PointerType::Eraser;
            else if (const Qt::MouseButtons button = sideButton(arg))
                held |= button;
            else
                at = parsePoint(arg);
        }
        const auto *device = stylus(type);
        if (click) {
            tablet(QEvent::TabletMove, device, at, 0, Qt::NoButton);
            QTest::qWait(20);
        }
        tablet(QEvent::TabletMove, device, at, 0, held);
        QTest::qWait(30);
        if (click) {
            tablet(QEvent::TabletMove, device, at, 0, Qt::NoButton);
            QTest::qWait(30);
        }
    }

    void touchDrag(const QStringList &args)
    {
        QList<QPointF> corners;
        for (const QString &arg : args)
            corners.append(parsePoint(arg));
        const QList<QPointF> points = densify(corners, 8);
        if (points.isEmpty())
            return;
        QTest::touchEvent(m_window, touchscreen()).press(0, points.first().toPoint());
        for (const QPointF &p : points.mid(1)) {
            QTest::touchEvent(m_window, touchscreen()).move(0, p.toPoint());
            QTest::qWait(4);
        }
        QTest::touchEvent(m_window, touchscreen()).release(0, points.last().toPoint());
        QTest::qWait(30);
    }

    /// Two fingers around a center, turning clockwise by some degrees.
    void turn(QPointF c, double apart, double degrees)
    {
        auto finger = [&](int step, int sign) {
            const double a = qDegreesToRadians(degrees * step / 20);
            return (c + QPointF(std::cos(a), std::sin(a)) * (sign * apart / 2)).toPoint();
        };
        QTest::touchEvent(m_window, touchscreen()).press(0, finger(0, -1)).press(1, finger(0, 1));
        for (int i = 1; i <= 20; ++i) {
            QTest::touchEvent(m_window, touchscreen()).move(0, finger(i, -1)).move(1, finger(i, 1));
            QTest::qWait(10);
        }
        QTest::touchEvent(m_window, touchscreen()).release(0, finger(20, -1)).release(1, finger(20, 1));
        QTest::qWait(100);
    }

    void pinch(QPointF center, qreal d0, qreal d1)
    {
        auto at = [center](qreal d, int side) { return (center + QPointF(side * d / 2, 0)).toPoint(); };
        QTest::touchEvent(m_window, touchscreen()).press(0, at(d0, -1)).press(1, at(d0, 1));
        for (int i = 1; i <= 12; ++i) {
            const qreal d = d0 + (d1 - d0) * i / 12;
            QTest::touchEvent(m_window, touchscreen()).move(0, at(d, -1)).move(1, at(d, 1));
            QTest::qWait(8);
        }
        QTest::touchEvent(m_window, touchscreen()).release(0, at(d1, -1)).release(1, at(d1, 1));
        QTest::qWait(30);
    }

    // Not findChild: Repeater delegates and popup contents have no QObject parent.
    static QQuickItem *findItem(QQuickItem *root, const QString &name)
    {
        if (root->objectName() == name && root->isVisible())
            return root;
        for (QQuickItem *child : root->childItems())
            if (QQuickItem *found = findItem(child, name))
                return found;
        return nullptr;
    }

    // An item scrolled out of sight (far down a settings section, say) comes into view first.
    static void reveal(QQuickItem *item)
    {
        for (QQuickItem *view = item->parentItem(); view; view = view->parentItem()) {
            if (!view->inherits("QQuickFlickable"))
                continue;
            auto *content = view->property("contentItem").value<QQuickItem *>();
            if (!content)
                continue;
            const QRectF r = item->mapRectToItem(content, QRectF(0, 0, item->width(), item->height()));
            const qreal y = view->property("contentY").toReal();
            if (r.top() >= y && r.bottom() <= y + view->height())
                continue;
            const qreal end = qMax(0.0, view->property("contentHeight").toReal() - view->height());
            view->setProperty("contentY", qBound(0.0, r.center().y() - view->height() / 2, end));
        }
    }

    bool clickItem(const QString &name, Qt::MouseButton button, Qt::KeyboardModifiers modifiers = {})
    {
        QQuickItem *item = findItem(m_window->contentItem(), name);
        if (!item)
            return false;
        reveal(item);
        const QPointF center = middle(item);
        QTest::mouseClick(m_window, button, modifiers, center.toPoint());
        QTest::qWait(60);
        return true;
    }

    QQuickWindow *m_window;
    QString m_shotDir;
    quint64 m_time = 1000;
};

}

void startUiTest(QQuickWindow *window, const QString &scriptPath, const QString &shotDir)
{
    QTimer::singleShot(800, window, [window, scriptPath, shotDir] {
        QFile file(scriptPath);
        int status = 0;
        if (!file.open(QIODevice::ReadOnly | QIODevice::Text)) {
            std::fprintf(stderr, "[uitest] ERROR: cannot open %s\n", qPrintable(scriptPath));
            status = 2;
        } else {
            Runner runner(window, shotDir);
            const QStringList lines = QString::fromUtf8(file.readAll()).split(u'\n');
            for (const QString &line : lines) {
                if (!runner.run(line.trimmed())) {
                    status = 1;
                    break;
                }
            }
        }
        std::fprintf(stderr, "[uitest] finished with status %d\n", status);
#if defined(Q_OS_IOS)
        // The simulator's console can lose the last lines.
        QDir().mkpath(shotDir);
        QFile result(shotDir + u"/status"_s);
        if (result.open(QIODevice::WriteOnly))
            result.write(QByteArray::number(status));
#endif
        QCoreApplication::exit(status);
    });
}
